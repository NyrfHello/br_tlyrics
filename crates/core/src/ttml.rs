use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use regex::Regex;
use serde::Deserialize;

use crate::paragraphs::package_lyrics;
use crate::shared::{is_cjk_char, lyrics_fit_duration, now_ms, parse_retry_after_ms};
use crate::{LyricsPayload, ParsedLine, ParsedLyrics, TimedWord, TrackInfo};

pub const BOIDU_BASE: &str = "https://lyrics-api.boidu.dev/getLyrics";
const BOIDU_COOLDOWN_MS: u64 = 2 * 60 * 1000;

static BOIDU_BLOCKED_UNTIL: AtomicU64 = AtomicU64::new(0);
static UNIT_TIME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(\d+(?:\.\d+)?)(ms|s|m|h)?$").unwrap());
static MULTI_SPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static ARTIST_PREFIX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^official\s+").unwrap());
static ARTIST_SUFFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*(?:-\s*topic|vevo)$").unwrap());

fn parse_ttml_time(raw: &str) -> Option<u64> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(cap) = UNIT_TIME_RE.captures(trimmed) {
        let val: f64 = cap[1].parse().ok()?;
        let scale = match cap.get(2).map(|m| m.as_str().to_ascii_lowercase()).as_deref() {
            Some("ms") => 1.0,
            Some("m") => 60_000.0,
            Some("h") => 3_600_000.0,
            _ => 1000.0,
        };
        if !val.is_finite() {
            return None;
        }
        return Some((val * scale).round().max(0.0) as u64);
    }

    let parts: Vec<&str> = trimmed.split(':').collect();
    if parts.len() != 2 && parts.len() != 3 {
        return None;
    }
    let mut seconds = 0.0f64;
    for part in parts {
        if part.is_empty() || !part.chars().all(|c| c.is_ascii_digit() || c == '.') {
            return None;
        }
        let num: f64 = part.parse().ok()?;
        seconds = seconds * 60.0 + num;
    }
    if !seconds.is_finite() {
        return None;
    }
    Some((seconds * 1000.0).round().max(0.0) as u64)
}

fn attr_value(e: &BytesStart<'_>, target_name: &str) -> Option<String> {
    for attr in e.attributes().flatten() {
        let key: &str = attr.key.as_ref();
        if key.eq_ignore_ascii_case(target_name) {
            return attr
                .normalized_value(quick_xml::XmlVersion::Implicit1_0)
                .ok()
                .map(|v| v.into_owned());
        }
    }
    None
}

fn is_local_name(raw_name: &str, expected: &str) -> bool {
    let local = match raw_name.rfind(':') {
        Some(idx) => &raw_name[idx + 1..],
        None => raw_name,
    };
    local.eq_ignore_ascii_case(expected)
}

struct SpanToken {
    text: String,
    begin_ms: Option<u64>,
    end_ms: Option<u64>,
}

fn resolve_entity(raw: &str) -> String {
    match raw {
        "amp" => "&".to_string(),
        "lt" => "<".to_string(),
        "gt" => ">".to_string(),
        "quot" => "\"".to_string(),
        "apos" => "'".to_string(),
        _ if raw.starts_with("#x") || raw.starts_with("#X") => u32::from_str_radix(&raw[2..], 16)
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_else(|| format!("&{raw};")),
        _ if let Some(dec) = raw.strip_prefix('#') => dec
            .parse::<u32>()
            .ok()
            .and_then(char::from_u32)
            .map(|c| c.to_string())
            .unwrap_or_else(|| format!("&{raw};")),
        _ => format!("&{raw};"),
    }
}

fn build_p_line(
    tokens: &[SpanToken],
    line_start_ms: u64,
    line_end_ms: u64,
    blank_before: bool,
) -> Option<ParsedLine> {
    let has_timed_span = tokens.iter().any(|t| t.begin_ms.is_some());
    if !has_timed_span {
        let joined: String = tokens.iter().map(|t| t.text.as_str()).collect();
        let plain = MULTI_SPACE_RE.replace_all(&joined, " ").trim().to_string();
        if plain.is_empty() {
            return None;
        }
        return Some(ParsedLine {
            timems: line_start_ms,
            text: plain,
            timedwords: None,
            endtimems: if line_end_ms > line_start_ms { line_end_ms } else { 0 },
            blankbefore: blank_before,
        });
    }

    let mut timed_words: Vec<TimedWord> = Vec::new();
    let mut prev_ended_with_space = true;
    let mut last_word_time = 0u64;
    let mut end_time_ms = line_end_ms.max(line_start_ms);

    for tok in tokens {
        if tok.text.is_empty() {
            continue;
        }
        if let Some(end_ms) = tok.end_ms
            && end_ms > end_time_ms
        {
            end_time_ms = end_ms;
        }
        if let Some(begin_ms) = tok.begin_ms
            && begin_ms > end_time_ms
        {
            end_time_ms = begin_ms;
        }

        let starts_with_space = tok.text.chars().next().is_some_and(char::is_whitespace);
        let parts: Vec<&str> = tok.text.split_whitespace().collect();
        if parts.is_empty() {
            prev_ended_with_space = true;
            continue;
        }

        let mut start_index = 0;
        if !starts_with_space && !prev_ended_with_space && !timed_words.is_empty() {
            let prev_last = timed_words.last().unwrap().text.chars().last();
            let next_first = parts[0].chars().next();
            if let (Some(pl), Some(nf)) = (prev_last, next_first)
                && !is_cjk_char(pl)
                && !is_cjk_char(nf)
            {
                timed_words.last_mut().unwrap().text.push_str(parts[0]);
                start_index = 1;
            }
        }

        let raw_time = tok.begin_ms.unwrap_or(line_start_ms);
        let safe = last_word_time.max(raw_time);
        for part in &parts[start_index..] {
            timed_words.push(TimedWord {
                text: (*part).to_string(),
                timems: safe,
            });
            last_word_time = safe;
        }
        prev_ended_with_space = tok.text.chars().last().is_some_and(char::is_whitespace);
    }

    if timed_words.is_empty() {
        return None;
    }
    let text = timed_words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
    Some(ParsedLine {
        timems: line_start_ms,
        text,
        timedwords: Some(timed_words),
        endtimems: end_time_ms,
        blankbefore: blank_before,
    })
}

struct PendingParagraph {
    begin_ms: u64,
    end_ms: u64,
    blank_before: bool,
    main_tokens: Vec<SpanToken>,
    all_tokens: Vec<SpanToken>,
}

pub fn parse_ttml(raw_xml: &str, duration_ms: u64) -> ParsedLyrics {
    if raw_xml.trim().is_empty() {
        return ParsedLyrics {
            synced: false,
            lines: Vec::new(),
        };
    }

    let mut reader = Reader::from_str(raw_xml);
    reader.config_mut().trim_text(false);

    let mut in_body = false;
    let mut first_in_div = true;
    let mut current_p: Option<PendingParagraph> = None;
    let mut span_stack: Vec<(Option<u64>, Option<u64>)> = Vec::new();
    let mut bg_depth = 0usize;
    let mut lines: Vec<ParsedLine> = Vec::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(Event::Start(e)) => {
                let name = e.name();
                if is_local_name(name.as_ref(), "body") {
                    if duration_ms > 0
                        && let Some(dur_attr) = attr_value(&e, "dur")
                        && let Some(body_dur) = parse_ttml_time(&dur_attr)
                        && body_dur.abs_diff(duration_ms) > 35_000
                    {
                        return ParsedLyrics {
                            synced: false,
                            lines: Vec::new(),
                        };
                    }
                    in_body = true;
                    first_in_div = true;
                } else if in_body && is_local_name(name.as_ref(), "div") {
                    first_in_div = true;
                } else if in_body && is_local_name(name.as_ref(), "p") {
                    if let Some(begin_attr) = attr_value(&e, "begin")
                        && let Some(begin_ms) = parse_ttml_time(&begin_attr)
                    {
                        let end_ms = attr_value(&e, "end")
                            .and_then(|v| parse_ttml_time(&v))
                            .unwrap_or(0);
                        let blank_before = first_in_div && !lines.is_empty();
                        current_p = Some(PendingParagraph {
                            begin_ms,
                            end_ms,
                            blank_before,
                            main_tokens: Vec::new(),
                            all_tokens: Vec::new(),
                        });
                        span_stack.clear();
                        bg_depth = 0;
                    }
                } else if in_body && current_p.is_some() && is_local_name(name.as_ref(), "span") {
                    let is_bg = attr_value(&e, "ttm:role").is_some_and(|r| r == "x-bg");
                    if bg_depth > 0 || is_bg {
                        bg_depth += 1;
                    } else {
                        let prev = span_stack.last().copied().unwrap_or((None, None));
                        let begin_ms = attr_value(&e, "begin")
                            .and_then(|v| parse_ttml_time(&v))
                            .or(prev.0);
                        let end_ms = attr_value(&e, "end")
                            .and_then(|v| parse_ttml_time(&v))
                            .or(prev.1);
                        span_stack.push((begin_ms, end_ms));
                    }
                } else if in_body && is_local_name(name.as_ref(), "br")
                    && let Some(ref mut p) = current_p
                {
                    let top = span_stack.last().copied().unwrap_or((None, None));
                    p.all_tokens.push(SpanToken {
                        text: " ".to_string(),
                        begin_ms: top.0,
                        end_ms: top.1,
                    });
                    if bg_depth == 0 {
                        p.main_tokens.push(SpanToken {
                            text: " ".to_string(),
                            begin_ms: top.0,
                            end_ms: top.1,
                        });
                    }
                }
            }
            Ok(Event::Empty(e)) => {
                if in_body
                    && is_local_name(e.name().as_ref(), "br")
                    && let Some(ref mut p) = current_p
                {
                    let top = span_stack.last().copied().unwrap_or((None, None));
                    p.all_tokens.push(SpanToken {
                        text: " ".to_string(),
                        begin_ms: top.0,
                        end_ms: top.1,
                    });
                    if bg_depth == 0 {
                        p.main_tokens.push(SpanToken {
                            text: " ".to_string(),
                            begin_ms: top.0,
                            end_ms: top.1,
                        });
                    }
                }
            }
            Ok(Event::Text(t)) => {
                if let Some(ref mut p) = current_p {
                    let text: &str = t.as_ref();
                    if !text.is_empty() {
                        let top = span_stack.last().copied().unwrap_or((None, None));
                        p.all_tokens.push(SpanToken {
                            text: text.to_string(),
                            begin_ms: top.0,
                            end_ms: top.1,
                        });
                        if bg_depth == 0 {
                            p.main_tokens.push(SpanToken {
                                text: text.to_string(),
                                begin_ms: top.0,
                                end_ms: top.1,
                            });
                        }
                    }
                }
            }
            Ok(Event::GeneralRef(r)) => {
                if let Some(ref mut p) = current_p {
                    let raw: &str = r.as_ref();
                    let resolved = resolve_entity(raw);
                    let top = span_stack.last().copied().unwrap_or((None, None));
                    p.all_tokens.push(SpanToken {
                        text: resolved.clone(),
                        begin_ms: top.0,
                        end_ms: top.1,
                    });
                    if bg_depth == 0 {
                        p.main_tokens.push(SpanToken {
                            text: resolved,
                            begin_ms: top.0,
                            end_ms: top.1,
                        });
                    }
                }
            }
            Ok(Event::End(e)) => {
                let name = e.name();
                if is_local_name(name.as_ref(), "body") {
                    in_body = false;
                } else if is_local_name(name.as_ref(), "span") && current_p.is_some() {
                    if bg_depth > 0 {
                        bg_depth -= 1;
                    } else {
                        span_stack.pop();
                    }
                } else if is_local_name(name.as_ref(), "p")
                    && let Some(p) = current_p.take()
                {
                    let entry = build_p_line(&p.main_tokens, p.begin_ms, p.end_ms, p.blank_before)
                        .or_else(|| build_p_line(&p.all_tokens, p.begin_ms, p.end_ms, p.blank_before));
                    if let Some(line) = entry {
                        lines.push(line);
                        first_in_div = false;
                    }
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => {
                return ParsedLyrics {
                    synced: false,
                    lines: Vec::new(),
                };
            }
            _ => {}
        }
        buf.clear();
    }

    if lines.is_empty() {
        return ParsedLyrics {
            synced: false,
            lines: Vec::new(),
        };
    }

    let was_unsorted = lines.windows(2).any(|w| w[1].timems < w[0].timems);
    lines.sort_by_key(|l| l.timems);
    if was_unsorted {
        for l in &mut lines {
            l.blankbefore = false;
        }
    }

    ParsedLyrics {
        synced: true,
        lines,
    }
}

fn clean_artist_name(artist: &str) -> String {
    let without_prefix = ARTIST_PREFIX_RE.replace(artist.trim(), "");
    ARTIST_SUFFIX_RE.replace(&without_prefix, "").trim().to_string()
}

#[derive(Deserialize)]
struct BoiduResponse {
    ttml: Option<String>,
}

pub async fn fetch_boidu_lyrics(
    client: &reqwest::Client,
    base_url: &str,
    track: &TrackInfo,
    duration_ms: u64,
) -> Option<LyricsPayload> {
    let title = track.title.trim();
    let raw_artist = track.artist.trim();
    if title.is_empty() || raw_artist.is_empty() {
        return None;
    }
    if now_ms() < BOIDU_BLOCKED_UNTIL.load(Ordering::Relaxed) {
        return None;
    }
    let cleaned = clean_artist_name(raw_artist);
    let artist = if cleaned.is_empty() { raw_artist } else { &cleaned };

    let mut params = vec![("s", title.to_string()), ("a", artist.to_string())];
    if !track.album.trim().is_empty() {
        params.push(("album", track.album.trim().to_string()));
    }
    let dur_sec = if duration_ms > 0 {
        (duration_ms as f64 / 1000.0).round() as u64
    } else {
        0
    };
    if dur_sec > 0 {
        params.push(("duration", dur_sec.to_string()));
    }

    let res = client
        .get(base_url)
        .query(&params)
        .timeout(Duration::from_secs(5))
        .send()
        .await
        .ok()?;

    let status = res.status().as_u16();
    if status == 401 || status == 404 {
        return None;
    }
    if status == 429 || status == 503 {
        let retry_after = res.headers().get("retry-after").and_then(|v| v.to_str().ok());
        BOIDU_BLOCKED_UNTIL.store(
            now_ms() + parse_retry_after_ms(retry_after, BOIDU_COOLDOWN_MS),
            Ordering::Relaxed,
        );
        return None;
    }
    if !res.status().is_success() {
        return None;
    }

    let data: BoiduResponse = res.json().await.ok()?;
    let raw_ttml = data.ttml.filter(|s| !s.trim().is_empty())?;
    let parsed = parse_ttml(&raw_ttml, duration_ms);
    let packaged = package_lyrics("ttml", &parsed, duration_ms)?;
    if !packaged.synced || !lyrics_fit_duration(&packaged, duration_ms) {
        return None;
    }
    Some(packaged)
}

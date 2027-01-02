use std::sync::LazyLock;

use regex::Regex;

use crate::shared::is_cjk_char;
use crate::{ParsedLine, ParsedLyrics, TimedWord};

static LEAD_STAMPS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^((?:\[\d{1,3}:[0-5]\d(?:\.\d{1,6})?\]\s*)+)").unwrap());
static LINE_STAMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[(\d{1,3}):([0-5]\d)(?:\.(\d{1,6}))?\]").unwrap());
static WORD_STAMP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"<(\d{1,3}):([0-5]\d)(?:\.(\d{1,6}))?>").unwrap());
static OFFSET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^\[offset:\s*([+-]?\d+)\s*\]$").unwrap());
static META_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^\[(?:ti|ar|al|au|lr|length|by|offset|re|tool|ve|la|id|total|totaltime|total_time|albumartist|copyright|translator|encoding|hash|sign|qq|ge|x-[a-z0-9-]+):[^\]]*\]$",
    )
    .unwrap()
});
static VOCALIST_PREFIX_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(?:v\d+|bg):\s*").unwrap());
static INSTRUMENTAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:[♪♫♬♩🎵🎶🎼\s.…—–\-~]+|\[?\s*instrumental\s*\]?)$").unwrap()
});
static MULTI_SPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

fn raw_stamp_to_ms(minutes: &str, seconds: &str, fraction: Option<&str>, offset_ms: i64, shift_ms: i64) -> i64 {
    let mins: i64 = minutes.parse().unwrap_or(0);
    let secs: i64 = seconds.parse().unwrap_or(0);
    let frac_ms = match fraction {
        Some(f) if !f.is_empty() => format!("0.{f}")
            .parse::<f64>()
            .map(|v| (v * 1000.0).round() as i64)
            .unwrap_or(0),
        _ => 0,
    };
    mins * 60_000 + secs * 1000 + frac_ms - offset_ms + shift_ms
}

fn stamp_to_ms(minutes: &str, seconds: &str, fraction: Option<&str>, offset_ms: i64, shift_ms: i64) -> u64 {
    raw_stamp_to_ms(minutes, seconds, fraction, offset_ms, shift_ms).max(0) as u64
}

fn add_word_chunk(
    chunk: &str,
    time_ms: u64,
    timed_words: &mut Vec<TimedWord>,
    prev_ended_with_space: &mut bool,
    last_word_time: &mut u64,
    stripped_prefix: &mut bool,
) {
    if chunk.is_empty() {
        return;
    }

    let owned;
    let text: &str = if !*stripped_prefix && timed_words.is_empty() {
        let trimmed_leading = chunk.trim_start();
        if let Some(m) = VOCALIST_PREFIX_RE.find(trimmed_leading) {
            *stripped_prefix = true;
            owned = trimmed_leading[m.end()..].to_string();
            &owned
        } else {
            chunk
        }
    } else {
        chunk
    };

    let starts_with_space = text.chars().next().is_some_and(char::is_whitespace);
    let parts: Vec<&str> = text.split_whitespace().collect();

    if parts.is_empty() {
        if text.chars().last().is_some_and(char::is_whitespace) {
            *prev_ended_with_space = true;
        }
        return;
    }

    *stripped_prefix = true;
    let mut start_index = 0;
    if !starts_with_space && !*prev_ended_with_space && !timed_words.is_empty() {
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

    let safe = (*last_word_time).max(time_ms);
    for part in &parts[start_index..] {
        timed_words.push(TimedWord {
            text: (*part).to_string(),
            timems: safe,
        });
        *last_word_time = safe;
    }
    *prev_ended_with_space = text.chars().last().is_some_and(char::is_whitespace);
}

fn parse_word_stamps(
    raw_text: &str,
    line_time_ms: u64,
    offset_ms: i64,
    shift_ms: i64,
) -> Option<(Vec<TimedWord>, u64)> {
    let stamps: Vec<regex::Captures<'_>> = WORD_STAMP_RE.captures_iter(raw_text).collect();
    if stamps.is_empty() {
        return None;
    }

    let mut timed_words = Vec::new();
    let mut prev_ended_with_space = true;
    let mut end_time_ms = line_time_ms;
    let mut last_word_time = 0;
    let mut stripped_prefix = false;

    let first_start = stamps[0].get(0).unwrap().start();
    if first_start > 0 {
        add_word_chunk(
            &raw_text[..first_start],
            line_time_ms,
            &mut timed_words,
            &mut prev_ended_with_space,
            &mut last_word_time,
            &mut stripped_prefix,
        );
    }

    for i in 0..stamps.len() {
        let cap = &stamps[i];
        let full = cap.get(0).unwrap();
        let start_idx = full.end();
        let end_idx = if i + 1 < stamps.len() {
            stamps[i + 1].get(0).unwrap().start()
        } else {
            raw_text.len()
        };
        let word_time = stamp_to_ms(
            &cap[1],
            &cap[2],
            cap.get(3).map(|m| m.as_str()),
            offset_ms,
            shift_ms,
        );
        if word_time > end_time_ms {
            end_time_ms = word_time;
        }
        add_word_chunk(
            &raw_text[start_idx..end_idx],
            word_time,
            &mut timed_words,
            &mut prev_ended_with_space,
            &mut last_word_time,
            &mut stripped_prefix,
        );
    }

    if timed_words.is_empty() {
        None
    } else {
        Some((timed_words, end_time_ms))
    }
}

fn apply_break_stamp(entries: &mut [ParsedLine], end_stamp: u64) {
    let mut best_idx: Option<usize> = None;
    for (i, entry) in entries.iter().enumerate() {
        if entry.timems < end_stamp {
            match best_idx {
                None => best_idx = Some(i),
                Some(b) if entry.timems >= entries[b].timems => best_idx = Some(i),
                _ => {}
            }
        }
    }
    if let Some(idx) = best_idx
        && end_stamp > entries[idx].endtimems
    {
        entries[idx].endtimems = end_stamp;
    }
}

pub fn parse_lrc(raw_text: &str) -> ParsedLyrics {
    if raw_text.is_empty() {
        return ParsedLyrics {
            synced: false,
            lines: Vec::new(),
        };
    }

    let cleaned = raw_text.trim_start_matches('\u{feff}').replace("\r\n", "\n").replace('\r', "\n");
    let raw_lines: Vec<&str> = cleaned.split('\n').collect();

    // first pass: apply [offset:...] file-wide per standard LRC
    let mut offset_ms: i64 = 0;
    for line in &raw_lines {
        if let Some(cap) = OFFSET_RE.captures(line.trim()) {
            offset_ms = cap[1].parse::<i64>().unwrap_or(0);
        }
    }

    let mut pending_blank = false;
    let mut entries: Vec<ParsedLine> = Vec::new();
    let mut plain_lines: Vec<ParsedLine> = Vec::new();

    for line in raw_lines {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            pending_blank = true;
            continue;
        }
        if OFFSET_RE.is_match(trimmed) {
            continue;
        }

        let Some(lead_match) = LEAD_STAMPS_RE.find(trimmed) else {
            if !META_RE.is_match(trimmed) {
                if INSTRUMENTAL_RE.is_match(trimmed) {
                    pending_blank = true;
                } else {
                    plain_lines.push(ParsedLine {
                        timems: 0,
                        text: trimmed.to_string(),
                        timedwords: None,
                        endtimems: 0,
                        blankbefore: pending_blank,
                    });
                    pending_blank = false;
                }
            }
            continue;
        };

        let stamps: Vec<regex::Captures<'_>> = LINE_STAMP_RE.captures_iter(lead_match.as_str()).collect();
        let after_lead = trimmed[lead_match.end()..].trim();
        let raw_content = VOCALIST_PREFIX_RE.replace(after_lead, "").trim().to_string();
        let without_word_stamps = WORD_STAMP_RE.replace_all(&raw_content, "");
        let without_prefix = VOCALIST_PREFIX_RE.replace(&without_word_stamps, "");
        let clean_text = MULTI_SPACE_RE.replace_all(&without_prefix, " ").trim().to_string();

        if clean_text.is_empty() || INSTRUMENTAL_RE.is_match(&clean_text) {
            for cap in &stamps {
                let end_stamp = stamp_to_ms(
                    &cap[1],
                    &cap[2],
                    cap.get(3).map(|m| m.as_str()),
                    offset_ms,
                    0,
                );
                apply_break_stamp(&mut entries, end_stamp);
            }
            pending_blank = true;
            continue;
        }

        // compute shift_ms from unclamped raw timestamps so positive offsets don't skew chorus repeats
        let first_raw_ms = raw_stamp_to_ms(
            &stamps[0][1],
            &stamps[0][2],
            stamps[0].get(3).map(|m| m.as_str()),
            offset_ms,
            0,
        );
        for (j, cap) in stamps.iter().enumerate() {
            let raw_ms = raw_stamp_to_ms(
                &cap[1],
                &cap[2],
                cap.get(3).map(|m| m.as_str()),
                offset_ms,
                0,
            );
            let time_ms = raw_ms.max(0) as u64;
            let shift_ms = raw_ms - first_raw_ms;
            let word_info = parse_word_stamps(&raw_content, time_ms, offset_ms, shift_ms);
            let (line_text, timed_words, end_time_ms) = match word_info {
                Some((words, end_ms)) => {
                    let joined = words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" ");
                    (joined, Some(words), end_ms)
                }
                None => (clean_text.clone(), None, 0),
            };
            entries.push(ParsedLine {
                timems: time_ms,
                text: line_text,
                timedwords: timed_words,
                endtimems: end_time_ms,
                blankbefore: j == 0 && pending_blank,
            });
        }
        pending_blank = false;
    }

    if !entries.is_empty() {
        let was_unsorted = entries.windows(2).any(|w| w[1].timems < w[0].timems);
        entries.sort_by_key(|e| e.timems);
        if was_unsorted {
            for e in &mut entries {
                e.blankbefore = false;
            }
        }
        return ParsedLyrics {
            synced: true,
            lines: entries,
        };
    }

    ParsedLyrics {
        synced: false,
        lines: plain_lines,
    }
}

use std::sync::LazyLock;

use regex::Regex;
use unicode_normalization::UnicodeNormalization;

use crate::shared::{is_cjk_char, is_trusted_synced};
use crate::{LineSpan, LyricsPayload, Paragraph, ParsedLine, ParsedLyrics, TimedWord};

const BREATH_PUNCTUATION: &[&str] = &["~", "...", ",", ";", ":", "—", "–", "-"];
static VOWEL_GROUP_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)[aeiouy]+").unwrap());

fn is_non_latin_letter(ch: char) -> bool {
    matches!(
        ch,
        '\u{0370}'..='\u{04ff}'
            | '\u{0590}'..='\u{06ff}'
            | '\u{0900}'..='\u{0e7f}'
    )
}

fn count_syllables(word: &str) -> u64 {
    let mut cjk_count = 0usize;
    let mut non_latin_count = 0usize;
    for ch in word.chars() {
        if is_cjk_char(ch) {
            cjk_count += 1;
        }
        if is_non_latin_letter(ch) {
            non_latin_count += 1;
        }
    }
    let non_latin_syllables = if non_latin_count > 0 {
        (non_latin_count as f64 / 2.5).ceil() as u64
    } else {
        0
    };

    let letters_only: String = word
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_ascii_lowercase())
        .collect();

    let mut latin_count = 0u64;
    if !letters_only.is_empty() {
        let vowel_groups = VOWEL_GROUP_RE.find_iter(&letters_only).count() as u64;
        latin_count = vowel_groups.max(1);

        // subtract silent trailing ascii "e" (like "like", "time"), not accented "é", "le", or "ee"
        let raw_lower: String = word
            .to_lowercase()
            .chars()
            .filter(|c| c.is_ascii_lowercase() || ('\u{00c0}'..='\u{024f}').contains(c))
            .collect();
        if letters_only.len() >= 4
            && raw_lower.ends_with('e')
            && !letters_only.ends_with("le")
            && !letters_only.ends_with("ee")
            && latin_count > 1
        {
            latin_count -= 1;
        }

        // extra hold time for stretched vowels like "iiiiiiiii~" or "timeee"
        let bytes = letters_only.as_bytes();
        let mut i = 0;
        while i < bytes.len() {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j] == bytes[i] {
                j += 1;
            }
            let run_len = j - i;
            if run_len >= 3 {
                latin_count += ((run_len - 1) / 2) as u64;
            }
            i = j;
        }
    }

    (cjk_count as u64 + non_latin_syllables + latin_count).max(1)
}

pub fn get_word_weight(word: &str) -> u64 {
    if !word.chars().any(char::is_alphanumeric) {
        return 1;
    }
    let mut weight = count_syllables(word);
    if BREATH_PUNCTUATION.iter().any(|p| word.ends_with(p)) {
        weight += 1;
    }
    weight
}

fn visual_char_count(text: &str) -> usize {
    let cjk = text.chars().filter(|&c| is_cjk_char(c)).count();
    text.chars().count() + cjk
}

fn should_start_new_paragraph(
    cur: &DraftParagraph,
    line: &ParsedLine,
    prev_vocal_end_ms: Option<u64>,
    new_word_count: usize,
    new_char_count: usize,
) -> bool {
    if line.blankbefore {
        return true;
    }
    if let Some(prev_end) = prev_vocal_end_ms
        && line.timems.saturating_sub(prev_end) >= 1000
    {
        return true;
    }
    cur.linecount >= 3 || cur.words.len() + new_word_count > 18 || cur.charcount + new_char_count > 44
}

fn estimate_line_words(words: &[&str], line_time_ms: u64, raw_span: u64) -> (Vec<TimedWord>, u64) {
    let mut total_weight = 0u64;
    let mut total_syllables = 0u64;
    let mut weights = Vec::with_capacity(words.len());
    for word in words {
        total_syllables += count_syllables(word);
        let w = get_word_weight(word);
        weights.push(w);
        total_weight += w;
    }

    if raw_span == 0 {
        let instant = words
            .iter()
            .map(|w| TimedWord {
                text: (*w).to_string(),
                timems: line_time_ms,
            })
            .collect();
        return (instant, line_time_ms);
    }

    let gap_margin = (raw_span / 4).min(120);
    let usable_span = raw_span.saturating_sub(gap_margin);
    let desired_span = (total_syllables * 450).min((total_syllables * 320).max(((raw_span as f64) * 0.8).round() as u64));
    let reveal_span = usable_span.min(desired_span);

    let mut result = Vec::with_capacity(words.len());
    let mut weight_so_far = 0u64;
    for (i, word) in words.iter().enumerate() {
        let offset = (weight_so_far as f64 / total_weight as f64) * reveal_span as f64;
        result.push(TimedWord {
            text: (*word).to_string(),
            timems: line_time_ms + offset.round() as u64,
        });
        weight_so_far += weights[i];
    }

    (result, line_time_ms + reveal_span)
}

struct DraftParagraph {
    startms: u64,
    endms: u64,
    blankbefore: bool,
    linecount: usize,
    charcount: usize,
    words: Vec<TimedWord>,
    lines: Vec<LineSpan>,
}

fn merge_orphan_paragraphs(paragraphs: Vec<DraftParagraph>) -> Vec<Paragraph> {
    const MAX_GAP_MS: u64 = 2500;
    let mut merged: Vec<DraftParagraph> = Vec::new();
    let mut iter = paragraphs.into_iter().peekable();

    while let Some(mut p) = iter.next() {
        if p.words.len() == 1 {
            let prev_gap = match merged.last() {
                Some(prev) if !p.blankbefore => Some(p.startms.saturating_sub(prev.endms)),
                _ => None,
            };
            let next_gap = match iter.peek() {
                Some(next) if !next.blankbefore => Some(next.startms.saturating_sub(p.endms)),
                _ => None,
            };
            let can_prev = prev_gap.is_some_and(|g| g < MAX_GAP_MS);
            let can_next = next_gap.is_some_and(|g| g < MAX_GAP_MS);

            if can_prev && (!can_next || prev_gap.unwrap() <= next_gap.unwrap()) {
                let prev = merged.last_mut().unwrap();
                prev.endms = prev.endms.max(p.endms);
                prev.words.append(&mut p.words);
                prev.lines.append(&mut p.lines);
                continue;
            }
            if can_next
                && let Some(next) = iter.peek_mut()
            {
                next.startms = next.startms.min(p.startms);
                next.endms = next.endms.max(p.endms);
                next.blankbefore = p.blankbefore;
                let mut combined_words = p.words;
                combined_words.append(&mut next.words);
                next.words = combined_words;
                let mut combined_lines = p.lines;
                combined_lines.append(&mut next.lines);
                next.lines = combined_lines;
                continue;
            }
        }
        merged.push(p);
    }

    merged
        .into_iter()
        .map(|p| Paragraph {
            startms: p.startms,
            endms: p.endms,
            words: p.words,
            lines: Some(p.lines),
        })
        .collect()
}

fn build_synced_paragraphs(lines: &[ParsedLine], duration_ms: u64) -> Vec<Paragraph> {
    let mut paragraphs: Vec<DraftParagraph> = Vec::new();
    let mut prev_vocal_end_ms: Option<u64> = None;

    for (i, line) in lines.iter().enumerate() {
        let words: Vec<&str> = line.text.split_whitespace().collect();
        if words.is_empty() {
            continue;
        }

        let has_next = i + 1 < lines.len();
        let raw_span = if has_next {
            lines[i + 1].timems.saturating_sub(line.timems)
        } else if duration_ms > line.timems {
            duration_ms - line.timems
        } else if let Some(ref tw) = line.timedwords {
            let last_end = line.endtimems.max(tw.last().map_or(line.timems, |w| w.timems)).max(line.timems);
            4000u64.max((last_end - line.timems) + 2500)
        } else {
            let total_syl: u64 = words.iter().map(|w| count_syllables(w)).sum();
            total_syl * 450 + 2500
        };

        let next_ms = line.timems + raw_span;
        let line_char_count = visual_char_count(&line.text);
        let new_para = match paragraphs.last() {
            None => true,
            Some(cur) => should_start_new_paragraph(
                cur,
                line,
                prev_vocal_end_ms,
                words.len(),
                line_char_count,
            ),
        };
        if new_para {
            paragraphs.push(DraftParagraph {
                startms: line.timems,
                endms: line.timems,
                blankbefore: line.blankbefore,
                linecount: 0,
                charcount: 0,
                words: Vec::new(),
                lines: Vec::new(),
            });
        }

        let prev_para_start_ms = if paragraphs.len() >= 2 {
            paragraphs[paragraphs.len() - 2].startms
        } else {
            0
        };
        let current = paragraphs.last_mut().unwrap();
        let prev_word_ms = current.words.last().map_or(0, |w| w.timems);
        let min_word_ms = prev_word_ms.max(prev_para_start_ms);

        let vocal_end_ms = if let Some(ref tw) = line.timedwords {
            let mut last_time = min_word_ms;
            for w in tw {
                let mut wt = w.timems;
                if has_next && wt > next_ms {
                    wt = next_ms;
                }
                if wt < last_time {
                    wt = last_time;
                }
                current.words.push(TimedWord {
                    text: w.text.clone(),
                    timems: wt,
                });
                last_time = wt;
            }
            let last_raw_word_ms = tw.last().map_or(0, |w| w.timems);
            if line.endtimems > last_raw_word_ms {
                let end = last_time.max(line.endtimems);
                if has_next { next_ms.min(end) } else { end }
            } else {
                let last_word = current.words.last().unwrap();
                let tail = last_word.timems + get_word_weight(&last_word.text) * 280;
                if has_next { next_ms.min(tail) } else { tail }
            }
        } else {
            let has_break_stamp = line.endtimems > line.timems;
            let line_span = if has_break_stamp {
                raw_span.min(line.endtimems - line.timems)
            } else {
                raw_span
            };
            let (est_words, est_end) = estimate_line_words(&words, line.timems, line_span);
            let mut last_time = min_word_ms;
            for w in est_words {
                let wt = last_time.max(w.timems);
                current.words.push(TimedWord {
                    text: w.text,
                    timems: wt,
                });
                last_time = wt;
            }
            if has_break_stamp {
                next_ms.min(last_time.max(line.endtimems))
            } else {
                last_time.max(est_end)
            }
        };

        if current.linecount == 0 {
            current.startms = current.words[0].timems;
        }

        let hold_ms = if line.timedwords.is_none() && line.endtimems > line.timems {
            0
        } else {
            900
        };
        let line_end = if has_next {
            next_ms.min(vocal_end_ms + hold_ms)
        } else {
            vocal_end_ms + hold_ms
        };
        current.endms = current.endms.max(line_end);
        let line_start_idx = current.words.len() - words.len();
        current.lines.push(LineSpan {
            text: line.text.clone(),
            startms: current.words[line_start_idx].timems,
            vocalendms: vocal_end_ms,
            nextms: next_ms,
        });
        current.linecount += 1;
        current.charcount += line_char_count;
        prev_vocal_end_ms = Some(vocal_end_ms);
    }

    for i in 0..paragraphs.len() {
        let mut end_ms = paragraphs[i].endms;
        if i + 1 < paragraphs.len() {
            end_ms = end_ms.min(paragraphs[i + 1].startms);
        }
        let start_ms = paragraphs[i].startms;
        paragraphs[i].endms = start_ms.max(end_ms);
    }

    merge_orphan_paragraphs(paragraphs)
}

fn build_unsynced_paragraphs(lines: &[ParsedLine]) -> Vec<Paragraph> {
    let mut paragraphs = Vec::new();
    let mut words: Vec<String> = Vec::new();
    let mut char_count = 0usize;
    let mut line_count = 0usize;

    for line in lines {
        let line_words: Vec<&str> = line.text.split_whitespace().collect();
        if line_words.is_empty() {
            continue;
        }
        let line_char_count = visual_char_count(&line.text);
        let too_big = line.blankbefore
            || line_count >= 3
            || words.len() + line_words.len() > 18
            || char_count + line_char_count > 44;
        if !words.is_empty() && too_big && (line.blankbefore || line_words.len() > 1) {
            paragraphs.push(Paragraph {
                startms: 0,
                endms: 0,
                words: words
                    .drain(..)
                    .map(|text| TimedWord { text, timems: 0 })
                    .collect(),
                lines: None,
            });
            char_count = 0;
            line_count = 0;
        }
        for w in line_words {
            words.push(w.to_string());
        }
        char_count += line_char_count;
        line_count += 1;
    }

    if !words.is_empty() {
        paragraphs.push(Paragraph {
            startms: 0,
            endms: 0,
            words: words
                .into_iter()
                .map(|text| TimedWord { text, timems: 0 })
                .collect(),
            lines: None,
        });
    }

    paragraphs
}

pub fn package_lyrics(source: &str, parsed: &ParsedLyrics, duration_ms: u64) -> Option<LyricsPayload> {
    if parsed.lines.is_empty() {
        return None;
    }

    let trusted_synced = is_trusted_synced(parsed);
    let paragraphs = if trusted_synced {
        build_synced_paragraphs(&parsed.lines, duration_ms)
    } else {
        build_unsynced_paragraphs(&parsed.lines)
    };

    let mut timed_line_count = 0usize;
    let mut whole_sec_count = 0usize;
    if trusted_synced {
        for line in &parsed.lines {
            if line.timedwords.is_some() {
                timed_line_count += 1;
            }
            if line.timems.is_multiple_of(1000) {
                whole_sec_count += 1;
            }
        }
    }

    let word_synced = trusted_synced && timed_line_count * 2 >= parsed.lines.len();
    let coarse_synced = trusted_synced
        && !word_synced
        && parsed.lines.len() >= 4
        && whole_sec_count * 10 >= parsed.lines.len() * 6;

    Some(LyricsPayload {
        status: "ready".to_string(),
        source: Some(source.to_string()),
        synced: trusted_synced,
        wordsynced: Some(word_synced),
        coarsesynced: Some(coarse_synced),
        textmode: None,
        targetlang: None,
        quotafinished: None,
        ratelimited: None,
        paragraphs,
    })
}

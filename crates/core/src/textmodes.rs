use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::paragraphs::get_word_weight;
use crate::shared::{
    RETRY_COOLDOWN_MS, compact_cjk_spaces, normalize_target_lang, now_ms, parse_retry_after_ms,
};
use crate::{LineSpan, LyricsPayload, Paragraph, TimedWord};

pub const GOOGLE_TRANSLATE_URL: &str = "https://translate.googleapis.com/translate_a/single";
pub const MYMEMORY_URL: &str = "https://api.mymemory.translated.net/get";
pub const KANJIAPI_BASE: &str = "https://kanjiapi.dev/v1/kanji/";
const PROVIDER_COOLDOWN_MS: u64 = 10 * 60 * 1000;
const MYMEMORY_MAX_BYTES: usize = 420;
const BATCH_LINES: usize = 20;
const BATCH_CHARS: usize = 1500;

static MULTI_SPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
static NON_LATIN_WORD_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{L}'\s]").unwrap());

static ENGLISH_WORDS: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    [
        "the", "you", "you're", "you'd", "you'll", "you've", "i'm", "i'll", "i've", "i'd",
        "it's", "that's", "don't", "won't", "can't", "didn't", "couldn't", "wouldn't", "your",
        "my", "our", "their", "with", "from", "that", "this", "what", "when", "where", "have",
        "just", "never", "always", "every", "everything", "nothing", "something", "all", "and",
        "but", "for", "are", "was", "were", "been", "will", "would", "could", "should", "there",
        "here", "love", "know", "want", "need", "feel", "tell", "come", "back", "like", "away",
        "yeah", "baby", "myself",
    ]
    .into_iter()
    .collect()
});

const HANGUL_INITIALS: &[&str] = &[
    "g", "kk", "n", "d", "tt", "r", "m", "b", "pp", "s", "ss", "", "j", "jj", "ch", "k", "t", "p",
    "h",
];
const HANGUL_VOWELS: &[&str] = &[
    "a", "ae", "ya", "yae", "eo", "e", "yeo", "ye", "o", "wa", "wae", "oe", "yo", "u", "wo", "we",
    "wi", "yu", "eu", "ui", "i",
];
const HANGUL_FINALS: &[&str] = &[
    "", "k", "k", "k", "n", "n", "n", "t", "l", "k", "m", "p", "l", "l", "p", "l", "m", "p", "p",
    "t", "t", "ng", "t", "t", "k", "t", "p", "h",
];

fn hangul_jamo(ch: char) -> Option<&'static str> {
    Some(match ch {
        'ㄱ' => "g", 'ㄲ' => "kk", 'ㄴ' => "n", 'ㄷ' => "d", 'ㄸ' => "tt", 'ㄹ' => "r",
        'ㅁ' => "m", 'ㅂ' => "b", 'ㅃ' => "pp", 'ㅅ' => "s", 'ㅆ' => "ss", 'ㅇ' => "",
        'ㅈ' => "j", 'ㅉ' => "jj", 'ㅊ' => "ch", 'ㅋ' => "k", 'ㅌ' => "t", 'ㅍ' => "p",
        'ㅎ' => "h", 'ㅏ' => "a", 'ㅐ' => "ae", 'ㅑ' => "ya", 'ㅒ' => "yae", 'ㅓ' => "eo",
        'ㅔ' => "e", 'ㅕ' => "yeo", 'ㅖ' => "ye", 'ㅗ' => "o", 'ㅘ' => "wa", 'ㅙ' => "wae",
        'ㅚ' => "oe", 'ㅛ' => "yo", 'ㅜ' => "u", 'ㅝ' => "wo", 'ㅞ' => "we", 'ㅟ' => "wi",
        'ㅠ' => "yu", 'ㅡ' => "eu", 'ㅢ' => "ui", 'ㅣ' => "i",
        _ => return None,
    })
}

fn kana_digraph(a: char, b: char) -> Option<&'static str> {
    Some(match (a, b) {
        ('き', 'ゃ') => "kya", ('き', 'ゅ') => "kyu", ('き', 'ょ') => "kyo",
        ('し', 'ゃ') => "sha", ('し', 'ゅ') => "shu", ('し', 'ょ') => "sho",
        ('ち', 'ゃ') => "cha", ('ち', 'ゅ') => "chu", ('ち', 'ょ') => "cho",
        ('に', 'ゃ') => "nya", ('に', 'ゅ') => "nyu", ('に', 'ょ') => "nyo",
        ('ひ', 'ゃ') => "hya", ('ひ', 'ゅ') => "hyu", ('ひ', 'ょ') => "hyo",
        ('み', 'ゃ') => "mya", ('み', 'ゅ') => "myu", ('み', 'ょ') => "myo",
        ('り', 'ゃ') => "rya", ('り', 'ゅ') => "ryu", ('り', 'ょ') => "ryo",
        ('ぎ', 'ゃ') => "gya", ('ぎ', 'ゅ') => "gyu", ('ぎ', 'ょ') => "gyo",
        ('じ', 'ゃ') => "ja", ('じ', 'ゅ') => "ju", ('じ', 'ょ') => "jo",
        ('ぢ', 'ゃ') => "ja", ('ぢ', 'ゅ') => "ju", ('ぢ', 'ょ') => "jo",
        ('び', 'ゃ') => "bya", ('び', 'ゅ') => "byu", ('び', 'ょ') => "byo",
        ('ぴ', 'ゃ') => "pya", ('ぴ', 'ゅ') => "pyu", ('ぴ', 'ょ') => "pyo",
        ('ふ', 'ぁ') => "fa", ('ふ', 'ぃ') => "fi", ('ふ', 'ぇ') => "fe", ('ふ', 'ぉ') => "fo",
        ('ゔ', 'ぁ') => "va", ('ゔ', 'ぃ') => "vi", ('ゔ', 'ぇ') => "ve", ('ゔ', 'ぉ') => "vo",
        ('し', 'ぇ') => "she", ('じ', 'ぇ') => "je", ('ぢ', 'ぇ') => "je", ('ち', 'ぇ') => "che",
        ('つ', 'ぁ') => "tsa", ('つ', 'ぃ') => "tsi", ('つ', 'ぇ') => "tse", ('つ', 'ぉ') => "tso",
        ('く', 'ぁ') => "kwa", ('く', 'ぃ') => "kwi", ('く', 'ぇ') => "kwe", ('く', 'ぉ') => "kwo",
        ('て', 'ぃ') => "ti", ('で', 'ぃ') => "di",
        ('う', 'ぃ') => "wi", ('う', 'ぇ') => "we", ('う', 'ぉ') => "wo",
        _ => return None,
    })
}

fn kana_single(ch: char) -> Option<&'static str> {
    Some(match ch {
        'あ' => "a", 'い' => "i", 'う' => "u", 'え' => "e", 'お' => "o",
        'か' => "ka", 'き' => "ki", 'く' => "ku", 'け' => "ke", 'こ' => "ko",
        'さ' => "sa", 'し' => "shi", 'す' => "su", 'せ' => "se", 'そ' => "so",
        'た' => "ta", 'ち' => "chi", 'つ' => "tsu", 'て' => "te", 'と' => "to",
        'な' => "na", 'に' => "ni", 'ぬ' => "nu", 'ね' => "ne", 'の' => "no",
        'は' => "ha", 'ひ' => "hi", 'ふ' => "fu", 'へ' => "he", 'ほ' => "ho",
        'ま' => "ma", 'み' => "mi", 'む' => "mu", 'め' => "me", 'も' => "mo",
        'や' => "ya", 'ゆ' => "yu", 'よ' => "yo",
        'ら' => "ra", 'り' => "ri", 'る' => "ru", 'れ' => "re", 'ろ' => "ro",
        'わ' => "wa", 'ゐ' => "wi", 'ゑ' => "we", 'を' => "wo", 'ん' => "n",
        'が' => "ga", 'ぎ' => "gi", 'ぐ' => "gu", 'げ' => "ge", 'ご' => "go",
        'ざ' => "za", 'じ' => "ji", 'ず' => "zu", 'ぜ' => "ze", 'ぞ' => "zo",
        'だ' => "da", 'ぢ' => "ji", 'づ' => "zu", 'で' => "de", 'ど' => "do",
        'ば' => "ba", 'び' => "bi", 'ぶ' => "bu", 'べ' => "be", 'ぼ' => "bo",
        'ぱ' => "pa", 'ぴ' => "pi", 'ぷ' => "pu", 'ぺ' => "pe", 'ぽ' => "po",
        'ぁ' => "a", 'ぃ' => "i", 'ぅ' => "u", 'ぇ' => "e", 'ぉ' => "o",
        'ゃ' => "ya", 'ゅ' => "yu", 'ょ' => "yo", 'ゔ' => "vu",
        _ => return None,
    })
}

fn cyrillic_char(ch: char) -> Option<&'static str> {
    Some(match ch {
        'а' => "a", 'б' => "b", 'в' => "v", 'г' => "g", 'д' => "d", 'е' => "e",
        'ё' => "yo", 'ж' => "zh", 'з' => "z", 'и' => "i", 'й' => "y", 'к' => "k",
        'л' => "l", 'м' => "m", 'н' => "n", 'о' => "o", 'п' => "p", 'р' => "r",
        'с' => "s", 'т' => "t", 'у' => "u", 'ф' => "f", 'х' => "kh", 'ц' => "ts",
        'ч' => "ch", 'ш' => "sh", 'щ' => "shch", 'ъ' => "", 'ы' => "y", 'ь' => "",
        'э' => "e", 'ю' => "yu", 'я' => "ya",
        _ => return None,
    })
}

fn is_kanji(ch: char) -> bool {
    ('\u{3400}'..='\u{9fff}').contains(&ch)
}

fn is_kana(ch: char) -> bool {
    matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{ff65}'..='\u{ff9f}')
}

fn is_hangul(ch: char) -> bool {
    matches!(ch, '\u{1100}'..='\u{11ff}' | '\u{3130}'..='\u{318f}' | '\u{ac00}'..='\u{d7af}')
}

fn to_hiragana(ch: char) -> char {
    let code = ch as u32;
    if (0x30a1..=0x30f6).contains(&code) {
        char::from_u32(code - 0x60).unwrap_or(ch)
    } else {
        ch
    }
}

fn normalize_halfwidth_katakana(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut hw = String::new();
    for ch in text.chars() {
        if ('\u{ff65}'..='\u{ff9f}').contains(&ch) {
            hw.push(ch);
        } else {
            if !hw.is_empty() {
                out.extend(hw.nfkc());
                hw.clear();
            }
            out.push(ch);
        }
    }
    if !hw.is_empty() {
        out.extend(hw.nfkc());
    }
    out
}

pub fn romanize_text(text: &str) -> String {
    // normalize only halfwidth katakana so Hangul compatibility jamo (ㅋ, ㅠ) stay intact
    let normalized = normalize_halfwidth_katakana(text);
    let chars: Vec<char> = normalized.chars().collect();
    let mut out = String::with_capacity(normalized.len());
    let mut double_next = false;
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        let code = ch as u32;
        if (0xac00..=0xd7a3).contains(&code) {
            let s = (code - 0xac00) as usize;
            out.push_str(HANGUL_INITIALS[s / 588]);
            out.push_str(HANGUL_VOWELS[(s % 588) / 28]);
            out.push_str(HANGUL_FINALS[s % 28]);
            double_next = false;
            i += 1;
            continue;
        }
        if let Some(jamo) = hangul_jamo(ch) {
            out.push_str(jamo);
            double_next = false;
            i += 1;
            continue;
        }

        let hira = to_hiragana(ch);
        if hira == 'っ' {
            if i + 1 < chars.len() {
                let next = chars[i + 1];
                if to_hiragana(next) != 'っ' && (is_kana(next) || is_kanji(next)) {
                    double_next = true;
                }
            }
            i += 1;
            continue;
        }
        if hira == 'ー' {
            if let Some(prev) = out.chars().last()
                && "aeiou".contains(prev)
            {
                out.push(prev);
            } else {
                out.push('-');
            }
            i += 1;
            continue;
        }

        let mut piece: Option<&'static str> = None;
        if i + 1 < chars.len()
            && let Some(dig) = kana_digraph(hira, to_hiragana(chars[i + 1]))
        {
            piece = Some(dig);
            i += 1;
        }
        if piece.is_none() {
            piece = kana_single(hira);
        }
        if let Some(p) = piece {
            if double_next
                && let Some(first) = p.chars().next()
                && !"aeiou".contains(first)
            {
                out.push(if first == 'c' { 't' } else { first });
            }
            out.push_str(p);
            double_next = false;
            i += 1;
            continue;
        }

        let mut cyr = None;
        for lc in ch.to_lowercase() {
            if let Some(mapped) = cyrillic_char(lc) {
                cyr = Some(mapped);
                break;
            }
        }
        if let Some(mapped) = cyr {
            out.push_str(mapped);
            double_next = false;
            i += 1;
            continue;
        }

        out.push(ch);
        double_next = false;
        i += 1;
    }

    out
}

pub fn decode_html_entities(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after_amp = &rest[amp + 1..];
        if let Some(semi) = after_amp.find(';') {
            let entity = &after_amp[..semi];
            let decoded = match entity {
                "amp" => Some("&".to_string()),
                "lt" => Some("<".to_string()),
                "gt" => Some(">".to_string()),
                "quot" => Some("\"".to_string()),
                "apos" | "#39" => Some("'".to_string()),
                _ if entity.starts_with("#x") || entity.starts_with("#X") => {
                    u32::from_str_radix(&entity[2..], 16)
                        .ok()
                        .and_then(char::from_u32)
                        .map(|c| c.to_string())
                }
                _ if let Some(dec) = entity.strip_prefix('#') => dec
                    .parse::<u32>()
                    .ok()
                    .and_then(char::from_u32)
                    .map(|c| c.to_string()),
                _ => None,
            };
            if let Some(rep) = decoded {
                out.push_str(&rep);
                rest = &after_amp[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after_amp;
    }
    out.push_str(rest);
    out
}

fn is_likely_english(text: &str) -> bool {
    let lowered = text.to_lowercase();
    let cleaned = NON_LATIN_WORD_RE.replace_all(&lowered, " ");
    let words: Vec<&str> = cleaned.split_whitespace().collect();
    if words.is_empty() {
        return true;
    }
    let hits = words.iter().filter(|w| ENGLISH_WORDS.contains(**w)).count();
    hits >= 2 || (words.len() <= 2 && hits == 1)
}

pub fn detect_language(text: &str) -> Option<&'static str> {
    let hangul = text.chars().filter(|&c| is_hangul(c)).count();
    let kana = text.chars().filter(|&c| is_kana(c)).count();
    if hangul > 0 && hangul >= kana {
        return Some("ko");
    }
    if kana > 0 {
        return Some("ja");
    }
    if text.chars().any(is_kanji) {
        return Some("zh-CN");
    }
    if text.chars().any(|c| ('\u{0400}'..='\u{04ff}').contains(&c)) {
        return Some("ru");
    }
    if text.chars().any(|c| ('\u{0370}'..='\u{03ff}').contains(&c)) {
        return Some("el");
    }
    if text.chars().any(|c| ('\u{0600}'..='\u{06ff}').contains(&c)) {
        return Some("ar");
    }
    if text.chars().any(|c| ('\u{0e00}'..='\u{0e7f}').contains(&c)) {
        return Some("th");
    }
    if text.chars().any(|c| ('\u{0900}'..='\u{097f}').contains(&c)) {
        return Some("hi");
    }
    None
}

fn detect_song_language(paragraphs: &[Paragraph]) -> Option<&'static str> {
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut kanji = 0usize;
    for p in paragraphs {
        for w in &p.words {
            for ch in w.text.chars() {
                if is_kana(ch) {
                    kana += 1;
                }
                if is_hangul(ch) {
                    hangul += 1;
                }
                if is_kanji(ch) {
                    kanji += 1;
                }
            }
        }
    }
    if kana > 0 && kana >= hangul && (kanji == 0 || kana * 10 >= kanji) {
        return Some("ja");
    }
    if hangul > 0 && hangul > kana {
        return Some("ko");
    }
    if kanji > 0 {
        return Some("zh-CN");
    }
    None
}

fn detect_line_lang(text: &str, song_lang: Option<&str>) -> Option<&'static str> {
    let hangul = text.chars().filter(|&c| is_hangul(c)).count();
    let kana = text.chars().filter(|&c| is_kana(c)).count();
    if hangul > 0 && hangul >= kana {
        return Some("ko");
    }
    if kana > 0 {
        return Some("ja");
    }
    if text.chars().any(is_kanji) {
        return Some(if song_lang == Some("ja") { "ja" } else { "zh-CN" });
    }
    detect_language(text)
}

fn normalize_punctuation(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let chars: Vec<char> = text.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        match ch {
            '、' | '，' => out.push_str(", "),
            '。' | '．' => out.push_str(". "),
            '！' => out.push_str("! "),
            '？' => out.push_str("? "),
            '；' => out.push_str("; "),
            '：' => out.push_str(": "),
            '…' => out.push_str("... "),
            '・' => out.push(' '),
            '.' => {
                let start = i;
                while i < chars.len() && chars[i] == '.' {
                    i += 1;
                }
                let run = i - start;
                out.extend(std::iter::repeat_n('.', run));
                if let Some(&next) = chars.get(i)
                    && !next.is_whitespace()
                    && !matches!(next, '.' | '…' | '"' | '\'' | '”' | '’' | ')' | ']' | ',' | '!' | '?')
                    && (run >= 2 || (!next.is_ascii_digit() && !out.chars().rev().nth(1).is_some_and(|p| p.is_ascii_digit())))
                {
                    out.push(' ');
                }
                continue;
            }
            ',' | ';' | '!' | '?' => {
                out.push(ch);
                if let Some(&next) = chars.get(i + 1)
                    && !next.is_whitespace()
                    && !next.is_ascii_digit()
                    && !matches!(next, ',' | ';' | '!' | '?' | '…' | '"' | '\'' | '”' | '’' | ')' | ']')
                {
                    out.push(' ');
                }
            }
            _ => out.push(ch),
        }
        i += 1;
    }
    MULTI_SPACE_RE.replace_all(&out, " ").trim().to_string()
}

fn has_same_token_shape(entry_text: &str, transformed_text: &str) -> bool {
    let orig_count = entry_text.split_whitespace().count();
    let new_count = transformed_text.split_whitespace().count();
    if orig_count != new_count {
        return false;
    }
    normalize_punctuation(entry_text).split_whitespace().count() == orig_count
}

fn pace_words(
    new_text: &str,
    start_ms: u64,
    vocal_end_ms: u64,
    next_ms: u64,
    original_words: &[TimedWord],
    prefer_exact: bool,
    same_token_shape: bool,
) -> Vec<TimedWord> {
    let words: Vec<&str> = new_text.split_whitespace().collect();
    if words.is_empty() {
        return Vec::new();
    }
    if start_ms == 0 && vocal_end_ms == 0 {
        return words
            .into_iter()
            .map(|w| TimedWord {
                text: w.to_string(),
                timems: 0,
            })
            .collect();
    }
    if prefer_exact && same_token_shape && original_words.len() == words.len() {
        return words
            .into_iter()
            .enumerate()
            .map(|(i, w)| TimedWord {
                text: w.to_string(),
                timems: original_words[i].timems,
            })
            .collect();
    }

    let first_ms = original_words
        .first()
        .map_or(start_ms, |w| w.timems.max(start_ms));
    if words.len() == 1 {
        return vec![TimedWord {
            text: words[0].to_string(),
            timems: first_ms,
        }];
    }
    if next_ms > 0 && next_ms <= first_ms {
        return words
            .into_iter()
            .map(|w| TimedWord {
                text: w.to_string(),
                timems: first_ms,
            })
            .collect();
    }

    let weights: Vec<u64> = words.iter().map(|w| get_word_weight(w)).collect();
    let total_weight: u64 = weights.iter().sum();

    // pin paced words to the real onset window when available so held final words don't drag late
    let orig_last_onset = if original_words.len() >= 2 {
        original_words.last().unwrap().timems
    } else {
        0
    };
    if orig_last_onset > first_ms {
        let span = (orig_last_onset - first_ms) as f64;
        let prefix_weight = (total_weight - weights[words.len() - 1]).max(1) as f64;
        let mut out = Vec::with_capacity(words.len());
        let mut weight_so_far = 0u64;
        let mut last_time = first_ms;
        for (i, word) in words.iter().enumerate() {
            let frac = if i == words.len() - 1 {
                1.0
            } else {
                weight_so_far as f64 / prefix_weight
            };
            let t = last_time.max(first_ms + (frac * span).round() as u64);
            out.push(TimedWord {
                text: (*word).to_string(),
                timems: t,
            });
            last_time = t;
            weight_so_far += weights[i];
        }
        return out;
    }

    let raw_span = vocal_end_ms.saturating_sub(first_ms);
    let max_allowed = if next_ms > first_ms {
        let gap = next_ms - first_ms;
        gap.saturating_sub((gap / 4).min(120))
    } else {
        raw_span.max(total_weight * 190)
    };
    if max_allowed == 0 {
        return words
            .into_iter()
            .map(|w| TimedWord {
                text: w.to_string(),
                timems: first_ms,
            })
            .collect();
    }

    let min_span = total_weight * 190;
    let max_natural = total_weight * 450;
    let target_span = max_allowed.min(min_span.max(raw_span.max(250).min(max_natural)));
    let mut out = Vec::with_capacity(words.len());
    let mut weight_so_far = 0u64;
    let mut last_time = first_ms;
    for (i, word) in words.iter().enumerate() {
        let offset = (weight_so_far as f64 / total_weight as f64) * target_span as f64;
        let t = last_time.max(first_ms + offset.round() as u64);
        out.push(TimedWord {
            text: (*word).to_string(),
            timems: t,
        });
        last_time = t;
        weight_so_far += weights[i];
    }
    out
}

struct EntrySlot {
    text: String,
    startms: u64,
    vocalendms: u64,
    nextms: u64,
    orig_words: Vec<TimedWord>,
    words: Vec<TimedWord>,
}

fn paragraph_entries(paragraph: &Paragraph) -> Vec<LineSpan> {
    if let Some(ref lines) = paragraph.lines
        && !lines.is_empty()
    {
        return lines.clone();
    }
    vec![LineSpan {
        text: paragraph.words.iter().map(|w| w.text.as_str()).collect::<Vec<_>>().join(" "),
        startms: paragraph.startms,
        vocalendms: paragraph.endms,
        nextms: paragraph.endms,
    }]
}

fn build_base_paragraph_lines(lyrics: &LyricsPayload, is_romaji: bool) -> Vec<Vec<EntrySlot>> {
    let mut out = Vec::with_capacity(lyrics.paragraphs.len());
    for p in &lyrics.paragraphs {
        let entries = paragraph_entries(p);
        let mut cursor = 0usize;
        let mut slots = Vec::with_capacity(entries.len());
        for entry in entries {
            let count = entry.text.split_whitespace().count();
            let slice_end = (cursor + count).min(p.words.len());
            let orig_words = p.words[cursor..slice_end].to_vec();
            cursor = slice_end;
            let words = if is_romaji {
                let clean_entry = compact_cjk_spaces(&entry.text);
                let rom = normalize_punctuation(&romanize_text(&clean_entry));
                if rom.is_empty() {
                    Vec::new()
                } else {
                    pace_words(
                        &rom,
                        entry.startms,
                        entry.vocalendms,
                        entry.nextms,
                        &orig_words,
                        true,
                        has_same_token_shape(&clean_entry, &rom),
                    )
                }
            } else {
                orig_words.clone()
            };
            slots.push(EntrySlot {
                text: entry.text,
                startms: entry.startms,
                vocalendms: entry.vocalendms,
                nextms: entry.nextms,
                orig_words,
                words,
            });
        }
        out.push(slots);
    }
    out
}

/// Preserve normal-mode paragraph boundaries 1-to-1 across all songs and target languages.
fn pack_paragraph(slots: &[EntrySlot], orig_start_ms: u64, orig_end_ms: u64) -> Option<Paragraph> {
    let unsynced = orig_start_ms == 0 && orig_end_ms == 0;
    let mut words = Vec::new();
    let mut last_time = orig_start_ms;
    for slot in slots {
        for w in &slot.words {
            let wt = if unsynced { 0 } else { last_time.max(w.timems) };
            words.push(TimedWord {
                text: w.text.clone(),
                timems: wt,
            });
            if !unsynced {
                last_time = wt;
            }
        }
    }
    if words.is_empty() {
        return None;
    }
    if unsynced {
        return Some(Paragraph {
            startms: 0,
            endms: 0,
            words,
            lines: None,
        });
    }
    let startms = words[0].timems;
    let last_word_time = words.last().unwrap().timems;
    let endms = startms.max(orig_end_ms.max(last_word_time));
    Some(Paragraph {
        startms,
        endms,
        words,
        lines: None,
    })
}

fn pack_all(lyrics: &LyricsPayload, para_lines: &[Vec<EntrySlot>]) -> Vec<Paragraph> {
    lyrics
        .paragraphs
        .iter()
        .zip(para_lines.iter())
        .filter_map(|(p, slots)| pack_paragraph(slots, p.startms, p.endms))
        .collect()
}

pub fn build_romaji_lyrics(lyrics: &LyricsPayload) -> LyricsPayload {
    let para_lines = build_base_paragraph_lines(lyrics, true);
    let mut out = lyrics.clone();
    out.textmode = Some("romaji".to_string());
    out.targetlang = None;
    out.paragraphs = pack_all(lyrics, &para_lines);
    out
}

fn pick_separator(texts: &[String]) -> Option<&'static str> {
    ["◆", "¤", "§"]
        .into_iter()
        .find(|&sep| texts.iter().all(|t| !t.contains(sep)))
}

#[derive(Debug, Clone)]
pub struct TextModeEndpoints {
    pub google_url: String,
    pub mymemory_url: String,
    pub kanjiapi_base: String,
}

impl Default for TextModeEndpoints {
    fn default() -> Self {
        Self {
            google_url: GOOGLE_TRANSLATE_URL.to_string(),
            mymemory_url: MYMEMORY_URL.to_string(),
            kanjiapi_base: KANJIAPI_BASE.to_string(),
        }
    }
}

struct BatchOutcome {
    ok: bool,
    rate_limited: bool,
    translations: Option<Vec<String>>,
    romajis: Option<Vec<String>>,
}

#[derive(Deserialize)]
struct MyMemoryResponse {
    #[serde(default, rename = "quotaFinished")]
    quota_finished: Option<bool>,
    #[serde(default, rename = "responseStatus")]
    response_status: Option<u16>,
    #[serde(default, rename = "responseDetails")]
    response_details: Option<String>,
    #[serde(default, rename = "responseData")]
    response_data: Option<MyMemoryData>,
}

#[derive(Deserialize)]
struct MyMemoryData {
    #[serde(default, rename = "translatedText")]
    translated_text: Option<String>,
}

#[derive(Deserialize)]
struct KanjiEntry {
    #[serde(default)]
    on_readings: Vec<String>,
    #[serde(default)]
    kun_readings: Vec<String>,
}

fn clean_stem(reading: &str) -> String {
    let trimmed = reading.trim_matches('-');
    match trimmed.find('.') {
        Some(idx) => trimmed[..idx].to_string(),
        None => trimmed.to_string(),
    }
}

fn pick_kanji_reading(entry: &KanjiEntry, is_compound: bool) -> String {
    if is_compound && let Some(first) = entry.on_readings.first() {
        return clean_stem(first);
    }
    if !entry.kun_readings.is_empty() {
        if let Some(plain) = entry.kun_readings.iter().find(|r| !r.starts_with('-')) {
            return clean_stem(plain);
        }
        return clean_stem(&entry.kun_readings[0]);
    }
    entry.on_readings.first().map(|r| clean_stem(r)).unwrap_or_default()
}

pub struct TextModeTransformer {
    endpoints: TextModeEndpoints,
    google_blocked_until: u64,
    mymemory_blocked_until: u64,
    kanjiapi_blocked_until: u64,
    active_key: Option<String>,
    romaji_slot: Option<(LyricsPayload, u64, bool)>,
    translation_slot: Option<(String, LyricsPayload, u64, bool)>,
}

impl Default for TextModeTransformer {
    fn default() -> Self {
        Self::new(TextModeEndpoints::default())
    }
}

impl TextModeTransformer {
    pub fn new(endpoints: TextModeEndpoints) -> Self {
        Self {
            endpoints,
            google_blocked_until: 0,
            mymemory_blocked_until: 0,
            kanjiapi_blocked_until: 0,
            active_key: None,
            romaji_slot: None,
            translation_slot: None,
        }
    }

    async fn fetch_google(
        &mut self,
        client: &reqwest::Client,
        query_text: &str,
        source_lang: &str,
        target_lang: &str,
        need_romaji: bool,
    ) -> (bool, bool, String, String) {
        if now_ms() < self.google_blocked_until {
            return (false, true, String::new(), String::new());
        }
        let mut url = format!(
            "{}?client=gtx&sl={}&tl={}&dt=t",
            self.endpoints.google_url,
            url::form_urlencoded::byte_serialize(source_lang.as_bytes()).collect::<String>(),
            url::form_urlencoded::byte_serialize(target_lang.as_bytes()).collect::<String>()
        );
        if need_romaji {
            url.push_str("&dt=rm");
        }
        let Ok(res) = client
            .post(&url)
            .form(&[("q", query_text)])
            .timeout(Duration::from_secs(5))
            .send()
            .await
        else {
            return (false, false, String::new(), String::new());
        };

        let status = res.status().as_u16();
        if !res.status().is_success() {
            let blocked = matches!(status, 429 | 403 | 503);
            if blocked {
                let retry = res.headers().get("retry-after").and_then(|v| v.to_str().ok());
                self.google_blocked_until =
                    now_ms() + parse_retry_after_ms(retry, PROVIDER_COOLDOWN_MS);
            }
            return (false, blocked, String::new(), String::new());
        }

        let Ok(data) = res.json::<serde_json::Value>().await else {
            self.google_blocked_until = now_ms() + PROVIDER_COOLDOWN_MS;
            return (false, true, String::new(), String::new());
        };
        let Some(rows) = data.get(0).and_then(|v| v.as_array()) else {
            return (false, false, String::new(), String::new());
        };

        let mut translated = String::new();
        let mut romaji = String::new();
        for row in rows {
            let Some(arr) = row.as_array() else { continue };
            if let Some(t) = arr.first().and_then(|v| v.as_str()) {
                translated.push_str(t);
            } else if arr.first().is_some_and(|v| v.is_null())
                && let Some(r) = arr.get(3).and_then(|v| v.as_str())
            {
                romaji.push_str(r);
            }
        }
        (true, false, translated, romaji)
    }

    async fn fetch_google_batch(
        &mut self,
        client: &reqwest::Client,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
        need_romaji: bool,
    ) -> BatchOutcome {
        if now_ms() < self.google_blocked_until {
            return BatchOutcome {
                ok: false,
                rate_limited: true,
                translations: None,
                romajis: None,
            };
        }
        if texts.len() == 1 {
            let (ok, rl, tr, rm) =
                self.fetch_google(client, &texts[0], source_lang, target_lang, need_romaji).await;
            if !ok {
                return BatchOutcome { ok: false, rate_limited: rl, translations: None, romajis: None };
            }
            let tr = tr.trim().to_string();
            let rm = rm.trim().to_lowercase();
            if (!need_romaji && tr.is_empty()) || (need_romaji && rm.is_empty()) {
                return BatchOutcome { ok: false, rate_limited: false, translations: None, romajis: None };
            }
            return BatchOutcome {
                ok: true,
                rate_limited: false,
                translations: Some(vec![if tr.is_empty() { texts[0].clone() } else { tr }]),
                romajis: Some(vec![if rm.is_empty() { romanize_text(&texts[0]) } else { rm }]),
            };
        }

        if let Some(sep) = pick_separator(texts) {
            let joined = texts.join(&format!("\n{sep}\n"));
            let (ok, rl, tr, rm) =
                self.fetch_google(client, &joined, source_lang, target_lang, need_romaji).await;
            if !ok {
                return BatchOutcome { ok: false, rate_limited: rl, translations: None, romajis: None };
            }
            let trs: Vec<String> = tr.split(sep).map(|s| s.trim().to_string()).collect();
            let rms: Vec<String> = if need_romaji {
                rm.split(sep).map(|s| s.trim().to_lowercase()).collect()
            } else {
                Vec::new()
            };
            let tr_ok = trs.len() == texts.len() && trs.iter().all(|s| !s.is_empty());
            let rm_ok = !need_romaji || (rms.len() == texts.len() && rms.iter().all(|s| !s.is_empty()));
            if tr_ok && rm_ok {
                return BatchOutcome {
                    ok: true,
                    rate_limited: false,
                    translations: Some(trs),
                    romajis: Some(rms),
                };
            }
        }

        let mut rate_limited = false;
        let mut any_failed = false;
        let mut translations = Vec::with_capacity(texts.len());
        let mut romajis = Vec::with_capacity(texts.len());
        for line in texts {
            if rate_limited || now_ms() < self.google_blocked_until {
                return BatchOutcome { ok: false, rate_limited: true, translations: None, romajis: None };
            }
            let (ok, rl, tr, rm) =
                self.fetch_google(client, line, source_lang, target_lang, need_romaji).await;
            if rl {
                rate_limited = true;
            }
            let tr = tr.trim().to_string();
            let rm = rm.trim().to_lowercase();
            let good = ok && if need_romaji { !rm.is_empty() } else { !tr.is_empty() };
            if good {
                translations.push(if tr.is_empty() { line.clone() } else { tr });
                romajis.push(if rm.is_empty() { romanize_text(line) } else { rm });
            } else {
                any_failed = true;
                translations.push(line.clone());
                romajis.push(romanize_text(line));
            }
        }
        BatchOutcome {
            ok: !any_failed,
            rate_limited,
            translations: Some(translations),
            romajis: Some(romajis),
        }
    }

    async fn fetch_mymemory(
        &mut self,
        client: &reqwest::Client,
        query_text: &str,
        source_lang: &str,
        target_lang: &str,
    ) -> (bool, bool, String) {
        if now_ms() < self.mymemory_blocked_until {
            return (false, true, String::new());
        }
        let pair_lang = if source_lang == "auto" { "autodetect" } else { source_lang };
        let pair = format!("{pair_lang}|{target_lang}");
        let Ok(res) = client
            .get(&self.endpoints.mymemory_url)
            .query(&[("q", query_text), ("langpair", &pair)])
            .timeout(Duration::from_secs(5))
            .send()
            .await
        else {
            return (false, false, String::new());
        };

        let status = res.status().as_u16();
        if !res.status().is_success() {
            if status == 429 {
                let retry = res.headers().get("retry-after").and_then(|v| v.to_str().ok());
                self.mymemory_blocked_until =
                    now_ms() + parse_retry_after_ms(retry, PROVIDER_COOLDOWN_MS);
            }
            return (false, status == 429, String::new());
        }

        let Ok(data) = res.json::<MyMemoryResponse>().await else {
            return (false, false, String::new());
        };
        if data.quota_finished.unwrap_or(false) || data.response_status == Some(429) {
            self.mymemory_blocked_until = now_ms() + PROVIDER_COOLDOWN_MS;
            return (false, true, String::new());
        }
        let details = data.response_details.unwrap_or_default().to_lowercase();
        if source_lang == "auto" && data.response_status == Some(403) && details.contains("distinct") {
            return (true, false, query_text.to_string());
        }
        if data.response_status == Some(200)
            && let Some(tr) = data
                .response_data
                .and_then(|d| d.translated_text)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
        {
            return (true, false, decode_html_entities(&tr));
        }
        (false, false, String::new())
    }

    async fn fetch_mymemory_batch(
        &mut self,
        client: &reqwest::Client,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
    ) -> BatchOutcome {
        if now_ms() < self.mymemory_blocked_until {
            return BatchOutcome {
                ok: false,
                rate_limited: true,
                translations: None,
                romajis: None,
            };
        }

        let mut chunks: Vec<Vec<(usize, &str)>> = Vec::new();
        let mut current: Vec<(usize, &str)> = Vec::new();
        let mut bytes = 0usize;
        for (idx, t) in texts.iter().enumerate() {
            let line_bytes = t.len() + 1;
            if !current.is_empty() && bytes + line_bytes > MYMEMORY_MAX_BYTES {
                chunks.push(current);
                current = Vec::new();
                bytes = 0;
            }
            current.push((idx, t.as_str()));
            bytes += line_bytes;
        }
        if !current.is_empty() {
            chunks.push(current);
        }

        let mut translations = texts.to_vec();
        let mut rate_limited = false;
        let mut any_failed = false;

        for chunk in chunks {
            if rate_limited || now_ms() < self.mymemory_blocked_until {
                rate_limited = true;
                any_failed = true;
                break;
            }
            let joined = chunk.iter().map(|(_, t)| *t).collect::<Vec<_>>().join("\n");
            let (ok, rl, tr) = self.fetch_mymemory(client, &joined, source_lang, target_lang).await;
            if rl {
                rate_limited = true;
                any_failed = true;
                break;
            }
            if ok {
                let parts: Vec<&str> = tr.split('\n').map(str::trim).collect();
                if parts.len() == chunk.len() && parts.iter().all(|s| !s.is_empty()) {
                    for (p, (idx, _)) in parts.iter().zip(chunk.iter()) {
                        translations[*idx] = (*p).to_string();
                    }
                    continue;
                }
            }
            for (idx, line) in chunk {
                if rate_limited || now_ms() < self.mymemory_blocked_until {
                    rate_limited = true;
                    any_failed = true;
                    break;
                }
                let (one_ok, one_rl, one_tr) =
                    self.fetch_mymemory(client, line, source_lang, target_lang).await;
                if one_rl {
                    rate_limited = true;
                    any_failed = true;
                    break;
                }
                if one_ok {
                    translations[idx] = one_tr;
                } else {
                    any_failed = true;
                }
            }
        }

        BatchOutcome {
            ok: !any_failed,
            rate_limited,
            translations: Some(translations),
            romajis: Some(Vec::new()),
        }
    }

    async fn fetch_kanjiapi_batch(
        &mut self,
        client: &reqwest::Client,
        texts: &[String],
    ) -> BatchOutcome {
        if now_ms() < self.kanjiapi_blocked_until {
            return BatchOutcome {
                ok: false,
                rate_limited: true,
                translations: None,
                romajis: None,
            };
        }
        let mut unique = Vec::new();
        let mut seen = HashSet::new();
        for line in texts {
            for ch in line.chars() {
                if is_kanji(ch) && seen.insert(ch) {
                    unique.push(ch);
                }
            }
        }
        let mut map: HashMap<char, KanjiEntry> = HashMap::new();
        let mut rate_limited = false;
        let mut server_failed = false;

        for ch in unique {
            let encoded = url::form_urlencoded::byte_serialize(ch.to_string().as_bytes()).collect::<String>();
            let url = format!("{}{encoded}", self.endpoints.kanjiapi_base);
            match client.get(&url).timeout(Duration::from_secs(5)).send().await {
                Ok(res) => {
                    let status = res.status().as_u16();
                    if status == 429 || status >= 500 {
                        rate_limited = status == 429;
                        server_failed = true;
                        let retry = res.headers().get("retry-after").and_then(|v| v.to_str().ok());
                        self.kanjiapi_blocked_until =
                            now_ms() + parse_retry_after_ms(retry, PROVIDER_COOLDOWN_MS);
                        break;
                    }
                    if res.status().is_success()
                        && let Ok(entry) = res.json::<KanjiEntry>().await
                    {
                        map.insert(ch, entry);
                    }
                }
                Err(_) => {
                    server_failed = true;
                    break;
                }
            }
        }

        if map.is_empty() {
            return BatchOutcome {
                ok: false,
                rate_limited,
                translations: None,
                romajis: None,
            };
        }

        let mut romajis = Vec::with_capacity(texts.len());
        for line in texts {
            let chars: Vec<char> = line.chars().collect();
            let mut kana = String::new();
            let mut prev_reading = String::new();
            for (j, &ch) in chars.iter().enumerate() {
                if ch == '々' && !prev_reading.is_empty() {
                    kana.push_str(&prev_reading);
                    continue;
                }
                if let Some(entry) = map.get(&ch) {
                    let prev_kanji = j > 0 && (is_kanji(chars[j - 1]) || chars[j - 1] == '々');
                    let next_kanji = j + 1 < chars.len() && (is_kanji(chars[j + 1]) || chars[j + 1] == '々');
                    let reading = pick_kanji_reading(entry, prev_kanji || next_kanji);
                    if !reading.is_empty() {
                        kana.push_str(&reading);
                        prev_reading = reading;
                        continue;
                    }
                }
                kana.push(ch);
                prev_reading.clear();
            }
            romajis.push(romanize_text(&kana));
        }

        BatchOutcome {
            ok: !server_failed,
            rate_limited,
            translations: Some(Vec::new()),
            romajis: Some(romajis),
        }
    }

    async fn fetch_batch(
        &mut self,
        client: &reqwest::Client,
        texts: &[String],
        source_lang: &str,
        target_lang: &str,
        need_romaji: bool,
    ) -> BatchOutcome {
        if texts.is_empty() {
            return BatchOutcome {
                ok: true,
                rate_limited: false,
                translations: Some(Vec::new()),
                romajis: Some(Vec::new()),
            };
        }
        let google = self
            .fetch_google_batch(client, texts, source_lang, target_lang, need_romaji)
            .await;
        if google.ok {
            return google;
        }

        let mut fallback = if need_romaji {
            if source_lang == "ja" {
                self.fetch_kanjiapi_batch(client, texts).await
            } else {
                return google;
            }
        } else {
            self.fetch_mymemory_batch(client, texts, source_lang, target_lang).await
        };
        if !fallback.ok && google.rate_limited {
            fallback.rate_limited = true;
        }
        fallback
    }

    pub async fn transform_lyrics(
        &mut self,
        client: &reqwest::Client,
        track_id: &str,
        lyrics: &LyricsPayload,
        mode: &str,
        raw_target_lang: &str,
    ) -> LyricsPayload {
        if lyrics.status != "ready" || mode == "normal" {
            return lyrics.clone();
        }
        let is_romaji = mode == "romaji";
        if !is_romaji && mode != "translation" {
            return lyrics.clone();
        }
        let target_lang = if is_romaji {
            "en".to_string()
        } else {
            normalize_target_lang(raw_target_lang)
        };

        let key = format!("{track_id}::{}", lyrics.source.as_deref().unwrap_or(""));
        if self.active_key.as_deref() != Some(key.as_str()) {
            self.active_key = Some(key);
            self.romaji_slot = None;
            self.translation_slot = None;
        }

        if is_romaji {
            let has_kanji = lyrics
                .paragraphs
                .iter()
                .any(|p| p.words.iter().any(|w| w.text.chars().any(is_kanji)));
            if !has_kanji {
                if let Some((ref cached, _, _)) = self.romaji_slot {
                    return cached.clone();
                }
                let built = build_romaji_lyrics(lyrics);
                self.romaji_slot = Some((built.clone(), 0, false));
                return built;
            }
            if let Some((ref cached, fail_until, _)) = self.romaji_slot
                && (fail_until == 0 || now_ms() < fail_until)
            {
                return cached.clone();
            }
        } else if let Some((ref cached_lang, ref cached, fail_until, _)) = self.translation_slot {
            if cached_lang == &target_lang && (fail_until == 0 || now_ms() < fail_until) {
                return cached.clone();
            }
            if cached_lang != &target_lang {
                self.translation_slot = None;
            }
        }

        type BatchItem = (String, Vec<(usize, usize)>);
        let song_lang = detect_song_language(&lyrics.paragraphs);
        let mut para_lines = build_base_paragraph_lines(lyrics, is_romaji);
        let mut groups: HashMap<String, Vec<BatchItem>> = HashMap::new();
        let mut dedup: HashMap<String, HashMap<String, usize>> = HashMap::new();

        for (pi, slots) in para_lines.iter().enumerate() {
            for (li, entry) in slots.iter().enumerate() {
                let query_text = compact_cjk_spaces(&entry.text);
                if is_romaji && !query_text.chars().any(is_kanji) {
                    continue;
                }
                let mut lang = detect_line_lang(&query_text, song_lang);
                if !is_romaji && lang.is_some_and(|l| l.eq_ignore_ascii_case(&target_lang)) {
                    continue;
                }
                if lang.is_none()
                    && !is_romaji
                    && query_text.chars().any(char::is_alphabetic)
                    && (target_lang != "en" || !is_likely_english(&query_text))
                {
                    lang = Some("auto");
                }
                let Some(lang) = lang else { continue };
                let list = groups.entry(lang.to_string()).or_default();
                let seen = dedup.entry(lang.to_string()).or_default();
                if let Some(&idx) = seen.get(&query_text) {
                    list[idx].1.push((pi, li));
                } else {
                    seen.insert(query_text.clone(), list.len());
                    list.push((query_text, vec![(pi, li)]));
                }
            }
        }

        let mut hit_quota = false;
        let mut any_failed = false;
        let mut had_any_data = false;

        let mut langs: Vec<String> = groups.keys().cloned().collect();
        langs.sort();
        for lang in langs {
            let items = groups.remove(&lang).unwrap();
            let mut batch: Vec<BatchItem> = Vec::new();
            let mut chars = 0usize;
            let mut batches = Vec::new();
            for item in items {
                let next_chars = chars + item.0.len() + 3;
                if !batch.is_empty() && (batch.len() >= BATCH_LINES || next_chars > BATCH_CHARS) {
                    batches.push(batch);
                    batch = Vec::new();
                    chars = 0;
                }
                chars += item.0.len() + 3;
                batch.push(item);
            }
            if !batch.is_empty() {
                batches.push(batch);
            }

            for b in batches {
                let texts: Vec<String> = b.iter().map(|(t, _)| t.clone()).collect();
                let res = self
                    .fetch_batch(client, &texts, &lang, &target_lang, is_romaji)
                    .await;
                if res.rate_limited {
                    hit_quota = true;
                }
                if !res.ok {
                    any_failed = true;
                }
                let payload_list = if is_romaji { res.romajis } else { res.translations };
                let Some(list) = payload_list else { continue };
                if list.is_empty() {
                    continue;
                }
                had_any_data = true;
                for (k, (_, targets)) in b.iter().enumerate() {
                    let Some(raw_next) = list.get(k) else { continue };
                    let next_text = normalize_punctuation(&if is_romaji {
                        romanize_text(raw_next)
                    } else {
                        raw_next.clone()
                    });
                    if next_text.is_empty() {
                        continue;
                    }
                    for &(pi, li) in targets {
                        let slot = &mut para_lines[pi][li];
                        let clean_orig = compact_cjk_spaces(&slot.text);
                        if !is_romaji && next_text.eq_ignore_ascii_case(clean_orig.trim()) {
                            continue;
                        }
                        slot.words = pace_words(
                            &next_text,
                            slot.startms,
                            slot.vocalendms,
                            slot.nextms,
                            &slot.orig_words,
                            is_romaji,
                            is_romaji && has_same_token_shape(&clean_orig, &next_text),
                        );
                    }
                }
            }
        }

        let mut result = lyrics.clone();
        result.textmode = Some(mode.to_string());
        result.targetlang = if is_romaji { None } else { Some(target_lang.clone()) };
        result.quotafinished = Some(hit_quota);
        result.paragraphs = pack_all(lyrics, &para_lines);

        let fail_until = if any_failed {
            now_ms() + RETRY_COOLDOWN_MS
        } else {
            0
        };
        if is_romaji {
            if !any_failed || had_any_data || self.romaji_slot.is_none() {
                self.romaji_slot = Some((result.clone(), fail_until, hit_quota));
            }
        } else if !any_failed || had_any_data || self.translation_slot.is_none() {
            self.translation_slot = Some((target_lang, result.clone(), fail_until, hit_quota));
        }

        result
    }
}

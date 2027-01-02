use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde::Deserialize;
use unicode_normalization::UnicodeNormalization;

use crate::lrc::parse_lrc;
use crate::paragraphs::package_lyrics;
use crate::shared::{lyrics_fit_duration, now_ms, parse_retry_after_ms};
use crate::{LyricsPayload, TrackInfo};

pub const LRCLIB_BASE: &str = "https://lrclib.net/api";
pub const USER_AGENT: &str = "br#tlyrics/0.1 (desktop prototype)";
const LRCLIB_COOLDOWN_MS: u64 = 2 * 60 * 1000;

const IGNORE_HINT_WORDS: &[&str] = &[
    "vocal", "vocals", "feat", "ft", "with", "from", "version", "ver", "edit", "mix", "remix",
    "live", "acoustic", "instrumental", "inst", "karaoke", "slowed", "sped", "speed", "reverb",
    "nightcore", "official", "audio", "video", "lyric", "lyrics",
];

const VERSION_MODIFIERS: &[&str] = &[
    "live", "acoustic", "remix", "karaoke", "instrumental", "slowed", "sped", "nightcore",
    "reverb", "demo", "orchestral", "piano",
];

static BRACKET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\s*[\(\[][^\(\)\[\]]*[\)\]]\s*").unwrap());
static HINT_BRACKET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\(\[]([^\)\]]+)[\)\]]").unwrap());
static HINT_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s.,/:;!?&-]+").unwrap());
static NON_TOKEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{L}\p{M}\p{N}\s]+").unwrap());
static MULTI_SPACE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
struct LrclibRecord {
    #[serde(default)]
    track_name: Option<String>,
    #[serde(default)]
    artist_name: Option<String>,
    #[serde(default)]
    album_name: Option<String>,
    #[serde(default)]
    duration: Option<serde_json::Value>,
    #[serde(default)]
    instrumental: Option<bool>,
    #[serde(default)]
    synced_lyrics: Option<String>,
    #[serde(default)]
    plain_lyrics: Option<String>,
}

fn remove_parentheses(text: &str) -> String {
    let mut out = text.to_string();
    loop {
        let next = BRACKET_RE.replace_all(&out, " ").into_owned();
        if next == out {
            break;
        }
        out = next;
    }
    let collapsed = MULTI_SPACE_RE.replace_all(&out, " ").trim().to_string();
    if collapsed.is_empty() {
        text.trim().to_string()
    } else {
        collapsed
    }
}

fn get_tokens(text: &str) -> Vec<String> {
    let lowered = text.to_lowercase();
    let stripped: String = lowered
        .nfd()
        .filter(|c| !('\u{0300}'..='\u{036f}').contains(c))
        .collect();
    // keep combining marks (\p{M}) so japanese dakuten (が, ば, ぱ) stay distinct
    let cleaned = NON_TOKEN_RE.replace_all(&stripped, " ");
    let nfc: String = cleaned.nfc().collect();
    nfc.split_whitespace().map(str::to_string).collect()
}

fn get_hint_words(title: &str) -> Vec<String> {
    let mut hints = Vec::new();
    for cap in HINT_BRACKET_RE.captures_iter(title) {
        for part in HINT_SPLIT_RE.split(&cap[1]) {
            let word = part.trim().to_lowercase();
            if word.chars().count() >= 3
                && !IGNORE_HINT_WORDS.contains(&word.as_str())
                && !hints.contains(&word)
            {
                hints.push(word);
            }
        }
    }
    hints
}

fn get_modifiers(text: &str) -> Vec<&'static str> {
    let tokens = get_tokens(text);
    VERSION_MODIFIERS
        .iter()
        .copied()
        .filter(|m| tokens.iter().any(|t| t == m))
        .collect()
}

fn token_overlap(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let mut remaining = b.to_vec();
    let mut hits = 0usize;
    for tok in a {
        if let Some(pos) = remaining.iter().position(|x| x == tok) {
            remaining.remove(pos);
            hits += 1;
        }
    }
    hits as f64 / a.len().max(b.len()) as f64
}

fn contains_all_tokens(needle: &[String], haystack: &[String]) -> bool {
    if needle.is_empty() || haystack.is_empty() {
        return false;
    }
    let mut remaining = haystack.to_vec();
    for tok in needle {
        if let Some(pos) = remaining.iter().position(|x| x == tok) {
            remaining.remove(pos);
        } else {
            return false;
        }
    }
    true
}

fn has_valid_artist_match(query_artist: &str, cand_artist: &str) -> bool {
    if query_artist.is_empty() || cand_artist.is_empty() {
        return false;
    }
    if query_artist == cand_artist {
        return true;
    }
    let q_tokens = get_tokens(query_artist);
    let c_tokens = get_tokens(cand_artist);
    if q_tokens.is_empty() || c_tokens.is_empty() {
        return false;
    }
    token_overlap(&q_tokens, &c_tokens) >= 0.6
        || (q_tokens.len() >= 2 && contains_all_tokens(&q_tokens, &c_tokens))
}

fn parse_duration(raw: Option<&serde_json::Value>) -> Option<f64> {
    let val = raw?;
    let num = match val {
        serde_json::Value::Number(n) => n.as_f64()?,
        serde_json::Value::String(s) if !s.trim().is_empty() => s.trim().parse::<f64>().ok()?,
        _ => return None,
    };
    if num.is_finite() && num > 0.0 {
        Some(num)
    } else {
        None
    }
}

fn is_reupload_match(
    query_title: &str,
    q_tokens: &[String],
    c_tokens: &[String],
    query_artist: &str,
    cand_dur: Option<f64>,
    duration_sec: u64,
    item: &LrclibRecord,
) -> bool {
    let Some(dur) = cand_dur else {
        return false;
    };
    if query_artist.is_empty() || q_tokens.len() < 2 || duration_sec == 0 {
        return false;
    }
    if (dur - duration_sec as f64).abs() > 3.0 {
        return false;
    }
    let q_artist_tokens = get_tokens(query_artist);
    if q_artist_tokens.is_empty()
        || !contains_all_tokens(q_tokens, c_tokens)
        || !contains_all_tokens(&q_artist_tokens, c_tokens)
    {
        return false;
    }
    let query_mods = get_modifiers(query_title);
    let cand_meta = format!(
        "{} {}",
        item.track_name.as_deref().unwrap_or(""),
        item.album_name.as_deref().unwrap_or("")
    );
    let cand_mods = get_modifiers(&cand_meta);
    for m in VERSION_MODIFIERS {
        if query_mods.contains(m) != cand_mods.contains(m) {
            return false;
        }
    }
    true
}

fn is_acceptable_match(
    item: &LrclibRecord,
    query_title: &str,
    query_artist: &str,
    duration_sec: u64,
) -> bool {
    let wants_inst = get_modifiers(query_title).contains(&"instrumental");
    if item.instrumental.unwrap_or(false) && !wants_inst {
        return false;
    }

    let q_clean = remove_parentheses(query_title).to_lowercase();
    let cand_name = item.track_name.as_deref().unwrap_or("");
    let c_clean = remove_parentheses(cand_name).to_lowercase();
    let q_tokens = get_tokens(&q_clean);
    let c_tokens = get_tokens(&c_clean);
    let cand_dur = parse_duration(item.duration.as_ref());

    if duration_sec > 0
        && let Some(dur) = cand_dur
        && (dur - duration_sec as f64).abs() > 35.0
    {
        return false;
    }

    if is_reupload_match(
        query_title,
        &q_tokens,
        &c_tokens,
        query_artist,
        cand_dur,
        duration_sec,
        item,
    ) {
        return true;
    }

    if q_tokens.is_empty() {
        if c_clean.is_empty() || q_clean != c_clean {
            return false;
        }
    } else if c_tokens.is_empty() || token_overlap(&q_tokens, &c_tokens) < 0.5 {
        return false;
    }

    let cand_artist = item.artist_name.as_deref().unwrap_or("").to_lowercase();
    if !query_artist.is_empty()
        && !cand_artist.is_empty()
        && !has_valid_artist_match(query_artist, &cand_artist)
    {
        let exact_tight = q_tokens.len() >= 2
            && duration_sec > 0
            && cand_dur.is_some_and(|dur| (dur - duration_sec as f64).abs() <= 3.0);
        if !exact_tight || token_overlap(&q_tokens, &c_tokens) < 0.9 {
            return false;
        }
    }

    true
}

fn rank_candidates<'a>(
    candidates: &'a [LrclibRecord],
    title: &str,
    clean_title: &str,
    artist: &str,
    hints: &[String],
    duration_sec: u64,
) -> Vec<&'a LrclibRecord> {
    let artist_lower = artist.to_lowercase();
    let title_tokens = get_tokens(clean_title);
    let query_mods = get_modifiers(title);
    let mut scored: Vec<(&LrclibRecord, i64)> = Vec::new();

    for item in candidates {
        let has_synced = item.synced_lyrics.as_deref().is_some_and(|s| !s.is_empty());
        let has_plain = item.plain_lyrics.as_deref().is_some_and(|s| !s.is_empty());
        if !has_synced && !has_plain {
            continue;
        }
        if !is_acceptable_match(item, title, &artist_lower, duration_sec) {
            continue;
        }

        let mut score: i64 = if has_synced { 35 } else { 10 };
        let cand_title = item.track_name.as_deref().unwrap_or("");
        let cand_tokens = get_tokens(&remove_parentheses(cand_title));
        score += (token_overlap(&title_tokens, &cand_tokens) * 50.0).round() as i64;

        let cand_artist = item.artist_name.as_deref().unwrap_or("").to_lowercase();
        if !artist_lower.is_empty() && !cand_artist.is_empty() {
            if cand_artist == artist_lower {
                score += 40;
            } else if has_valid_artist_match(&artist_lower, &cand_artist) {
                score += 25;
            }
        }

        let cand_meta = format!("{} {}", cand_title, item.album_name.as_deref().unwrap_or("")).to_lowercase();
        for hint in hints {
            if cand_meta.contains(hint) {
                score += 15;
            }
        }

        let cand_mods = get_modifiers(&cand_meta);
        for m in VERSION_MODIFIERS {
            if query_mods.contains(m) != cand_mods.contains(m) {
                score -= 30;
            }
        }

        match parse_duration(item.duration.as_ref()) {
            Some(dur) if duration_sec > 0 => {
                let diff = (dur - duration_sec as f64).abs();
                if diff <= 2.0 {
                    score += 50;
                } else if diff <= 5.0 {
                    score += 35;
                } else if diff <= 10.0 {
                    score += 20;
                } else if diff <= 20.0 {
                    score += 5;
                } else {
                    score -= (diff - 20.0).round().min(25.0) as i64;
                }
            }
            None if duration_sec > 0 => score -= 10,
            _ => {}
        }

        scored.push((item, score));
    }

    scored.sort_by_key(|a| std::cmp::Reverse(a.1));
    scored.into_iter().map(|(item, _)| item).collect()
}

fn rate_limited_none() -> LyricsPayload {
    let mut p = LyricsPayload::none();
    p.ratelimited = Some(true);
    p
}

pub struct LrclibClient {
    base_url: String,
    blocked_until_ms: u64,
}

impl Default for LrclibClient {
    fn default() -> Self {
        Self::new(LRCLIB_BASE)
    }
}

impl LrclibClient {
    pub fn new(base_url: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            blocked_until_ms: 0,
        }
    }

    async fn fetch_json(
        &mut self,
        client: &reqwest::Client,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<(bool, Option<serde_json::Value>), reqwest::Error> {
        if now_ms() < self.blocked_until_ms {
            return Ok((true, None));
        }
        let url = format!("{}/{path}", self.base_url.trim_end_matches('/'));
        let res = client
            .get(&url)
            .query(query)
            .header("User-Agent", USER_AGENT)
            .timeout(Duration::from_secs(5))
            .send()
            .await?;

        let status = res.status().as_u16();
        if status == 404 {
            return Ok((false, None));
        }
        if status == 429 || status == 503 {
            let retry_after = res.headers().get("retry-after").and_then(|v| v.to_str().ok());
            self.blocked_until_ms = now_ms() + parse_retry_after_ms(retry_after, LRCLIB_COOLDOWN_MS);
            return Ok((true, None));
        }
        if !res.status().is_success() {
            return Ok((false, None));
        }
        Ok((false, res.json().await.ok()))
    }

    pub async fn fetch_lyrics(
        &mut self,
        client: &reqwest::Client,
        track: &TrackInfo,
        duration_ms: u64,
    ) -> Option<LyricsPayload> {
        let title = track.title.trim();
        let artist = track.artist.trim();
        let album = track.album.trim();
        if title.is_empty() {
            return None;
        }
        if now_ms() < self.blocked_until_ms {
            return Some(rate_limited_none());
        }

        let duration_sec = if duration_ms > 0 {
            (duration_ms as f64 / 1000.0).round() as u64
        } else {
            0
        };
        let clean_title = remove_parentheses(title);
        let hints = get_hint_words(title);
        let artist_lower = artist.to_lowercase();
        let mut plain_fallback: Option<LyricsPayload> = None;
        let mut rate_limited = false;

        if !artist.is_empty() {
            let mut params = vec![
                ("track_name", title.to_string()),
                ("artist_name", artist.to_string()),
            ];
            if !album.is_empty() {
                params.push(("album_name", album.to_string()));
            }
            if (1..=3600).contains(&duration_sec) {
                params.push(("duration", duration_sec.to_string()));
            }
            if let Ok((rl, maybe_json)) = self.fetch_json(client, "get", &params).await {
                if rl {
                    rate_limited = true;
                } else if let Some(json) = maybe_json
                    && let Ok(record) = serde_json::from_value::<LrclibRecord>(json)
                    && is_acceptable_match(&record, title, &artist_lower, duration_sec)
                {
                    let synced = record
                        .synced_lyrics
                        .as_deref()
                        .and_then(|s| package_lyrics("lrclib", &parse_lrc(s), duration_ms));
                    let sync_invalid = synced
                        .as_ref()
                        .is_some_and(|r| r.synced && !lyrics_fit_duration(r, duration_ms));
                    if let Some(res) = synced
                        && res.synced
                        && !sync_invalid
                    {
                        return Some(res);
                    }
                    if !sync_invalid
                        && let Some(plain) = record.plain_lyrics.as_deref()
                    {
                        plain_fallback = package_lyrics("lrclib", &parse_lrc(plain), duration_ms);
                    }
                }
            }
        }

        if rate_limited {
            return Some(plain_fallback.unwrap_or_else(rate_limited_none));
        }

        let mut queries: Vec<Vec<(&str, String)>> = Vec::new();
        if !hints.is_empty() {
            queries.push(vec![("q", format!("{clean_title} {}", hints.join(" ")))]);
        }
        if !artist.is_empty() {
            queries.push(vec![
                ("track_name", clean_title.clone()),
                ("artist_name", artist.to_string()),
            ]);
            queries.push(vec![("q", format!("{clean_title} {artist}"))]);
        }
        queries.push(vec![("q", clean_title.clone())]);

        for q in queries {
            let Ok((rl, maybe_json)) = self.fetch_json(client, "search", &q).await else {
                continue;
            };
            if rl {
                rate_limited = true;
                break;
            }
            let Some(json) = maybe_json else { continue };
            let Ok(list) = serde_json::from_value::<Vec<LrclibRecord>>(json) else {
                continue;
            };
            let ranked = rank_candidates(&list, title, &clean_title, artist, &hints, duration_sec);
            for item in ranked {
                let synced = item
                    .synced_lyrics
                    .as_deref()
                    .and_then(|s| package_lyrics("lrclib", &parse_lrc(s), duration_ms));
                let sync_invalid = synced
                    .as_ref()
                    .is_some_and(|r| r.synced && !lyrics_fit_duration(r, duration_ms));
                if let Some(res) = synced
                    && res.synced
                    && !sync_invalid
                {
                    return Some(res);
                }
                if !sync_invalid
                    && plain_fallback.is_none()
                    && let Some(plain) = item.plain_lyrics.as_deref()
                {
                    plain_fallback = package_lyrics("lrclib", &parse_lrc(plain), duration_ms);
                }
            }
        }

        if let Some(plain) = plain_fallback {
            return Some(plain);
        }
        if rate_limited {
            return Some(rate_limited_none());
        }
        None
    }
}

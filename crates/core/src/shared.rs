use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::{LyricsPayload, ParsedLyrics};

pub const RETRY_COOLDOWN_MS: u64 = 15_000;
pub const MAX_RETRY_AFTER_MS: u64 = 30 * 60 * 1000;

pub fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{1100}'..='\u{11ff}'
            | '\u{3040}'..='\u{30ff}'
            | '\u{3130}'..='\u{318f}'
            | '\u{3400}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
            | '\u{ff65}'..='\u{ff9f}'
    )
}

pub fn is_cjk_no_space_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3005}'
            | '\u{3040}'..='\u{30ff}'
            | '\u{3400}'..='\u{9fff}'
            | '\u{ff65}'..='\u{ff9f}'
    )
}

/// Collapse artificial spaces between word-synced Japanese/Chinese characters
/// (including `々`), while keeping Korean Hangul spacing intact.
pub fn compact_cjk_spaces(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut prev_non_space: Option<char> = None;

    while let Some(ch) = chars.next() {
        if ch.is_whitespace() {
            let mut ws = String::new();
            ws.push(ch);
            while let Some(&next) = chars.peek() {
                if next.is_whitespace() {
                    ws.push(chars.next().unwrap());
                } else {
                    break;
                }
            }
            let drop_ws = prev_non_space.is_some_and(is_cjk_no_space_char)
                && chars.peek().copied().is_some_and(is_cjk_no_space_char);
            if !drop_ws {
                out.push_str(&ws);
            }
        } else {
            out.push(ch);
            prev_non_space = Some(ch);
        }
    }

    out
}

pub fn normalize_target_lang(raw: &str) -> String {
    let text = raw.trim();
    if text.is_empty() {
        return "en".to_string();
    }
    let parts: Vec<&str> = text.split('-').collect();
    if parts.len() > 2 {
        return "en".to_string();
    }
    let lang = parts[0];
    if !(2..=3).contains(&lang.len()) || !lang.chars().all(|c| c.is_ascii_alphabetic()) {
        return "en".to_string();
    }
    if parts.len() == 1 {
        return lang.to_ascii_lowercase();
    }
    let region = parts[1];
    if !(2..=4).contains(&region.len()) || !region.chars().all(|c| c.is_ascii_alphanumeric()) {
        return "en".to_string();
    }
    let normalized_region = if region.len() == 4 {
        let mut r = region.chars();
        let first = r.next().unwrap().to_ascii_uppercase();
        format!("{first}{}", r.as_str().to_ascii_lowercase())
    } else {
        region.to_ascii_uppercase()
    };
    format!("{}-{normalized_region}", lang.to_ascii_lowercase())
}

pub fn is_trusted_synced(parsed: &ParsedLyrics) -> bool {
    parsed.synced && parsed.lines.len() >= 2
}

pub fn lyrics_fit_duration(result: &LyricsPayload, duration_ms: u64) -> bool {
    if !result.synced || duration_ms == 0 || result.paragraphs.is_empty() {
        return true;
    }
    let first_ms = result.paragraphs[0].startms;
    let last_ms = result.paragraphs[result.paragraphs.len() - 1].startms;
    if first_ms >= duration_ms {
        return false;
    }
    if last_ms > duration_ms.saturating_add(15_000) {
        return false;
    }
    true
}

pub fn parse_retry_after_ms(header_value: Option<&str>, fallback_ms: u64) -> u64 {
    let Some(raw) = header_value.map(str::trim).filter(|s| !s.is_empty()) else {
        return fallback_ms;
    };
    if let Ok(seconds) = raw.parse::<f64>()
        && seconds.is_finite()
        && seconds > 0.0
    {
        return ((seconds * 1000.0).round() as u64).min(MAX_RETRY_AFTER_MS);
    }
    if let Ok(date) = httpdate::parse_http_date(raw)
        && let Ok(diff) = date.duration_since(SystemTime::now())
    {
        return (diff.as_millis() as u64).min(MAX_RETRY_AFTER_MS);
    }
    fallback_ms
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or(Duration::ZERO)
        .as_millis() as u64
}

pub fn http_client() -> reqwest::Client {
    reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .build()
        .expect("reqwest client builds")
}

/// HTTPS client using bundled Mozilla WebPKI roots (no platform verifier / JNI init required).
#[cfg(feature = "tls-webpki-roots")]
pub fn http_client_webpki() -> reqwest::Client {
    let root_store =
        rustls::RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
    let provider = std::sync::Arc::new(rustls::crypto::aws_lc_rs::default_provider());
    let tls = rustls::ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("default tls protocol versions")
        .with_root_certificates(root_store)
        .with_no_client_auth();
    reqwest::Client::builder()
        .timeout(Duration::from_secs(5))
        .use_preconfigured_tls(tls)
        .build()
        .expect("reqwest webpki client builds")
}

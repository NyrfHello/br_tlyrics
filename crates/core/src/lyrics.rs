use std::collections::HashSet;
use std::path::Path;
use std::sync::LazyLock;

use lofty::file::TaggedFileExt;
use lofty::probe::Probe;
use lofty::tag::{ItemKey, ItemValue};
use regex::Regex;

use crate::lrc::parse_lrc;
use crate::lrclib::{LRCLIB_BASE, LrclibClient};
use crate::paragraphs::package_lyrics;
use crate::shared::{RETRY_COOLDOWN_MS, lyrics_fit_duration, now_ms};
use crate::ttml::{BOIDU_BASE, fetch_boidu_lyrics};
use crate::{LyricsPayload, TrackInfo};

const SIDECAR_EXTS: &[&str] = &["elrc", "lrc", "ELRC", "LRC"];
const MAX_SIDECAR_BYTES: u64 = 512 * 1024;
const MAX_RETRIES: u32 = 4;

static LYRIC_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^(?:lyrics(?:-[a-z0-9-]+)?|unsynced ?lyrics|synced ?lyrics|©lyr|slt|sylt|uslt|wm/lyrics(?:_synchronised)?)$",
    )
    .unwrap()
});

async fn read_sidecar_lyrics(filepath: Option<&str>, duration_ms: u64) -> Option<LyricsPayload> {
    let raw_path = filepath?;
    let path = Path::new(raw_path);
    let stem = path.file_stem()?;
    let parent = path.parent()?;
    let mut seen_inodes = HashSet::new();
    let mut line_synced: Option<LyricsPayload> = None;
    let mut plain: Option<LyricsPayload> = None;

    for ext in SIDECAR_EXTS {
        let mut lrc_name = stem.to_os_string();
        lrc_name.push(".");
        lrc_name.push(ext);
        let lrc_path = parent.join(lrc_name);
        let Ok(meta) = tokio::fs::metadata(&lrc_path).await else {
            continue;
        };
        if !meta.is_file() || meta.len() > MAX_SIDECAR_BYTES {
            continue;
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            if !seen_inodes.insert(meta.ino()) {
                continue;
            }
        }
        #[cfg(not(unix))]
        {
            let _ = &mut seen_inodes;
        }

        let Ok(text) = tokio::fs::read_to_string(&lrc_path).await else {
            continue;
        };
        let parsed = parse_lrc(&text);
        let Some(packaged) = package_lyrics("sidecar", &parsed, duration_ms) else {
            continue;
        };
        if packaged.is_wordsynced() {
            return Some(packaged);
        }
        if packaged.synced && line_synced.is_none() {
            line_synced = Some(packaged);
        } else if plain.is_none() {
            plain = Some(packaged);
        }
    }

    line_synced.or(plain)
}

fn read_embedded_lyrics(filepath: Option<&str>, duration_ms: u64) -> Option<LyricsPayload> {
    let raw_path = filepath?;
    let path = Path::new(raw_path);
    if !path.is_file() {
        return None;
    }
    let tagged = Probe::open(path).ok()?.read().ok()?;
    let mut line_synced: Option<LyricsPayload> = None;
    let mut plain: Option<LyricsPayload> = None;

    for tag in tagged.tags() {
        let tag_type = tag.tag_type();
        for item in tag.items() {
            let is_lyric_key = matches!(item.key(), ItemKey::Lyrics | ItemKey::UnsyncLyrics)
                || item
                    .key()
                    .map_key(tag_type)
                    .is_some_and(|raw_key| LYRIC_TAG_RE.is_match(raw_key.trim()));
            if !is_lyric_key {
                continue;
            }
            let value = match item.value() {
                ItemValue::Text(s) => s.as_str(),
                _ => continue,
            };
            if value.trim().is_empty() {
                continue;
            }
            let parsed = parse_lrc(value);
            let Some(packaged) = package_lyrics("embedded", &parsed, duration_ms) else {
                continue;
            };
            if packaged.is_wordsynced() {
                return Some(packaged);
            }
            if packaged.synced && line_synced.is_none() {
                line_synced = Some(packaged);
            } else if plain.is_none() {
                plain = Some(packaged);
            }
        }
    }

    line_synced.or(plain)
}

pub struct LyricsResolver {
    boidu_base: String,
    lrclib: LrclibClient,
    current_key: Option<String>,
    current_duration_ms: u64,
    current_lyrics: Option<LyricsPayload>,
    retry_count: u32,
    retry_at_ms: u64,
}

impl Default for LyricsResolver {
    fn default() -> Self {
        Self::new(BOIDU_BASE, LRCLIB_BASE)
    }
}

impl LyricsResolver {
    pub fn new(boidu_base: impl Into<String>, lrclib_base: impl Into<String>) -> Self {
        Self {
            boidu_base: boidu_base.into(),
            lrclib: LrclibClient::new(lrclib_base),
            current_key: None,
            current_duration_ms: 0,
            current_lyrics: None,
            retry_count: 0,
            retry_at_ms: 0,
        }
    }

    fn track_key(track: &TrackInfo) -> String {
        format!(
            "{}::{}::{}::{}::{}",
            track.id,
            track.title,
            track.artist,
            track.album,
            track.filepath.as_deref().unwrap_or("")
        )
    }

    pub async fn resolve_now(
        &mut self,
        client: &reqwest::Client,
        track: &TrackInfo,
        duration_ms: u64,
    ) -> LyricsPayload {
        let sidecar = read_sidecar_lyrics(track.filepath.as_deref(), duration_ms).await;
        if let Some(ref s) = sidecar
            && s.is_wordsynced()
            && lyrics_fit_duration(s, duration_ms)
        {
            return s.clone();
        }

        let embedded = read_embedded_lyrics(track.filepath.as_deref(), duration_ms);
        if let Some(ref e) = embedded
            && e.is_wordsynced()
            && lyrics_fit_duration(e, duration_ms)
        {
            return e.clone();
        }

        // online TTML upgrades embedded line-synced tags and coarse/out-of-range sidecars
        let ttml = fetch_boidu_lyrics(client, &self.boidu_base, track, duration_ms).await;
        if let Some(ref t) = ttml
            && t.is_wordsynced()
        {
            return t.clone();
        }

        let ttml_precise = ttml.as_ref().is_some_and(|t| t.synced && !t.is_coarsesynced());
        let sidecar_fits = sidecar
            .as_ref()
            .is_some_and(|s| s.synced && lyrics_fit_duration(s, duration_ms));
        let embedded_fits = embedded
            .as_ref()
            .is_some_and(|e| e.synced && lyrics_fit_duration(e, duration_ms));

        if sidecar_fits && !sidecar.as_ref().unwrap().is_coarsesynced() {
            return sidecar.unwrap();
        }
        if ttml_precise {
            return ttml.unwrap();
        }
        if embedded_fits && !embedded.as_ref().unwrap().is_coarsesynced() {
            return embedded.unwrap();
        }

        // LRCLIB fallback also upgrades coarse/out-of-range local tags when precise
        let online = self.lrclib.fetch_lyrics(client, track, duration_ms).await;
        if let Some(ref o) = online
            && o.synced
            && !o.is_coarsesynced()
        {
            return o.clone();
        }

        if sidecar_fits {
            return sidecar.unwrap();
        }
        if embedded_fits {
            return embedded.unwrap();
        }
        if let Some(ref t) = ttml
            && t.synced
        {
            return t.clone();
        }
        if let Some(ref o) = online
            && o.synced
        {
            return o.clone();
        }

        sidecar
            .or(embedded)
            .or(online)
            .unwrap_or_else(LyricsPayload::none)
    }

    pub async fn get_lyrics_for_track(
        &mut self,
        client: &reqwest::Client,
        track: &TrackInfo,
        duration_ms: u64,
        is_playing: bool,
    ) -> LyricsPayload {
        if track.title.is_empty() && track.filepath.as_deref().unwrap_or("").is_empty() {
            return LyricsPayload::none();
        }
        let key = Self::track_key(track);
        let same_key = self.current_key.as_deref() == Some(key.as_str());
        let duration_arrived = same_key
            && self.current_duration_ms == 0
            && duration_ms > 0
            && self.current_lyrics.as_ref().is_some_and(|l| {
                l.status == "none"
                    || matches!(l.source.as_deref(), Some("lrclib") | Some("ttml"))
                    || !l.synced
            });
        let should_retry = is_playing
            && same_key
            && self.current_lyrics.as_ref().is_some_and(|l| l.status == "none")
            && self.retry_count < MAX_RETRIES
            && now_ms() >= self.retry_at_ms;

        if same_key
            && !duration_arrived
            && !should_retry
            && let Some(ref cached) = self.current_lyrics
        {
            return cached.clone();
        }

        if !same_key {
            self.retry_count = 0;
        }
        let result = self.resolve_now(client, track, duration_ms).await;
        if result.status == "none" {
            let delay = RETRY_COOLDOWN_MS * (1u64 << self.retry_count.min(6));
            self.retry_count += 1;
            self.retry_at_ms = now_ms() + delay;
        } else {
            self.retry_count = 0;
            self.retry_at_ms = 0;
        }
        self.current_key = Some(key);
        self.current_duration_ms = duration_ms;
        self.current_lyrics = Some(result.clone());
        result
    }
}

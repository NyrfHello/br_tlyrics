use std::sync::{Arc, Mutex};

use tokio::sync::{Mutex as AsyncMutex, Notify};

use crate::live::TextMode;
use crate::lyrics::LyricsResolver;
use crate::shared::{RETRY_COOLDOWN_MS, normalize_target_lang, now_ms};
use crate::textmodes::{TextModeTransformer, build_romaji_lyrics};
use crate::{HttpClient, LyricsPayload, TrackInfo};

const MAX_RETRIES: u32 = 4;

pub fn fnv1a_hex(input: &str) -> String {
    let mut hash: u64 = 0xcbf29ce484222325;
    for byte in input.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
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

fn has_kanji(lyrics: &LyricsPayload) -> bool {
    lyrics.paragraphs.iter().any(|p| {
        p.words
            .iter()
            .any(|w| w.text.chars().any(|c| ('\u{3400}'..='\u{9fff}').contains(&c)))
    })
}

pub struct SessionCache {
    pub seq: u64,
    lyrics_key: Option<String>,
    lyrics_duration_ms: u64,
    lyrics: Option<LyricsPayload>,
    lyrics_loading_key: Option<String>,
    lyrics_req_id: u64,
    retry_count: u32,
    retry_at_ms: u64,
    mode_key: Option<String>,
    romaji: Option<LyricsPayload>,
    romaji_loading: bool,
    romaji_fail_until: u64,
    romaji_req_id: u64,
    translation_lang: Option<String>,
    translation: Option<LyricsPayload>,
    translation_loading: bool,
    translation_fail_until: u64,
    translation_req_id: u64,
}

impl Default for SessionCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SessionCache {
    pub fn new() -> Self {
        Self {
            seq: 0,
            lyrics_key: None,
            lyrics_duration_ms: 0,
            lyrics: None,
            lyrics_loading_key: None,
            lyrics_req_id: 0,
            retry_count: 0,
            retry_at_ms: 0,
            mode_key: None,
            romaji: None,
            romaji_loading: false,
            romaji_fail_until: 0,
            romaji_req_id: 0,
            translation_lang: None,
            translation: None,
            translation_loading: false,
            translation_fail_until: 0,
            translation_req_id: 0,
        }
    }

    pub fn next_seq(&mut self) -> u64 {
        self.seq += 1;
        self.seq
    }

    fn reset_modes(&mut self, next_mode_key: String) {
        self.mode_key = Some(next_mode_key);
        self.romaji = None;
        self.romaji_loading = false;
        self.romaji_fail_until = 0;
        self.romaji_req_id += 1;
        self.translation_lang = None;
        self.translation = None;
        self.translation_loading = false;
        self.translation_fail_until = 0;
        self.translation_req_id += 1;
    }
}

/// Shared single-song lyrics & mode resolver for desktop and mobile backends.
pub struct SessionContext {
    pub http: HttpClient,
    pub resolver: Arc<AsyncMutex<LyricsResolver>>,
    pub transformer: Arc<AsyncMutex<TextModeTransformer>>,
    pub cache: Arc<Mutex<SessionCache>>,
    pub wake: Arc<Notify>,
}

impl SessionContext {
    pub fn new(http: HttpClient, wake: Arc<Notify>) -> Self {
        Self {
            http,
            resolver: Arc::new(AsyncMutex::new(LyricsResolver::default())),
            transformer: Arc::new(AsyncMutex::new(TextModeTransformer::default())),
            cache: Arc::new(Mutex::new(SessionCache::new())),
            wake,
        }
    }

    pub fn next_seq(&self) -> u64 {
        self.cache.lock().unwrap().next_seq()
    }

    pub fn resolve_lyrics(
        &self,
        track: &TrackInfo,
        duration_ms: u64,
        is_playing: bool,
    ) -> LyricsPayload {
        if track.title.is_empty() && track.filepath.as_deref().unwrap_or("").is_empty() {
            return LyricsPayload::none();
        }
        let key = track_key(track);
        let now = now_ms();
        let spawn_req = {
            let mut cache = self.cache.lock().unwrap();
            let same_key = cache.lyrics_key.as_deref() == Some(key.as_str());
            let duration_arrived = same_key
                && cache.lyrics_duration_ms == 0
                && duration_ms > 0
                && cache.lyrics_loading_key.as_deref() != Some(key.as_str())
                && cache.lyrics.as_ref().is_some_and(|l| {
                    l.status == "none"
                        || matches!(l.source.as_deref(), Some("lrclib") | Some("ttml"))
                        || !l.synced
                });
            let should_retry = is_playing
                && same_key
                && cache.lyrics.as_ref().is_some_and(|l| l.status == "none")
                && cache.retry_count < MAX_RETRIES
                && now >= cache.retry_at_ms;

            if same_key
                && !duration_arrived
                && !should_retry
                && let Some(ref ready) = cache.lyrics
            {
                return ready.clone();
            }

            if !same_key || duration_arrived || should_retry {
                if !same_key {
                    cache.retry_count = 0;
                }
                cache.lyrics_key = Some(key.clone());
                cache.lyrics_duration_ms = duration_ms;
                cache.lyrics = None;
                cache.lyrics_loading_key = None;
                cache.retry_at_ms = 0;
                cache.reset_modes(String::new());
            }

            if cache.lyrics_loading_key.as_deref() != Some(key.as_str()) {
                cache.lyrics_loading_key = Some(key.clone());
                cache.lyrics_req_id += 1;
                Some(cache.lyrics_req_id)
            } else {
                None
            }
        };

        if let Some(req_id) = spawn_req {
            let resolver = Arc::clone(&self.resolver);
            let cache = Arc::clone(&self.cache);
            let wake = Arc::clone(&self.wake);
            let http = self.http.clone();
            let track_owned = track.clone();
            let key_owned = key;
            tokio::spawn(async move {
                let result = resolver
                    .lock()
                    .await
                    .resolve_now(&http, &track_owned, duration_ms)
                    .await;
                {
                    let mut c = cache.lock().unwrap();
                    if c.lyrics_req_id != req_id
                        || c.lyrics_key.as_deref() != Some(key_owned.as_str())
                    {
                        return;
                    }
                    c.lyrics_loading_key = None;
                    if result.status == "none" {
                        let delay = RETRY_COOLDOWN_MS * (1u64 << c.retry_count.min(6));
                        c.retry_count += 1;
                        c.retry_at_ms = now_ms() + delay;
                    } else {
                        c.retry_count = 0;
                        c.retry_at_ms = 0;
                    }
                    c.lyrics = Some(result);
                }
                wake.notify_one();
            });
        }

        LyricsPayload::loading(None, None)
    }

    pub fn resolve_mode(
        &self,
        track_id: &str,
        base_lyrics: &LyricsPayload,
        mode: TextMode,
        raw_tl: &str,
    ) -> LyricsPayload {
        if base_lyrics.status != "ready" || mode == TextMode::Normal {
            return base_lyrics.clone();
        }
        let is_romaji = mode == TextMode::Romaji;
        let target_lang = if is_romaji {
            "en".to_string()
        } else {
            normalize_target_lang(raw_tl)
        };
        let next_mode_key = format!(
            "{track_id}::{}::{}::{}",
            base_lyrics.source.as_deref().unwrap_or(""),
            base_lyrics.paragraphs.len(),
            base_lyrics.paragraphs.first().map_or(0, |p| p.startms)
        );
        let now = now_ms();

        let spawn_req = {
            let mut cache = self.cache.lock().unwrap();
            if cache.mode_key.as_deref() != Some(next_mode_key.as_str()) {
                cache.reset_modes(next_mode_key.clone());
            }

            if is_romaji {
                if !has_kanji(base_lyrics) {
                    if cache.romaji.is_none() {
                        cache.romaji = Some(build_romaji_lyrics(base_lyrics));
                    }
                    return cache.romaji.clone().unwrap();
                }
                if let Some(ref ready) = cache.romaji
                    && (cache.romaji_fail_until == 0 || now < cache.romaji_fail_until)
                {
                    return ready.clone();
                }
                if !cache.romaji_loading {
                    cache.romaji_loading = true;
                    cache.romaji_req_id += 1;
                    Some(cache.romaji_req_id)
                } else {
                    return cache
                        .romaji
                        .clone()
                        .unwrap_or_else(|| build_romaji_lyrics(base_lyrics));
                }
            } else {
                if cache.translation_lang.as_deref() != Some(target_lang.as_str()) {
                    cache.translation_lang = Some(target_lang.clone());
                    cache.translation = None;
                    cache.translation_loading = false;
                    cache.translation_fail_until = 0;
                    cache.translation_req_id += 1;
                }
                if let Some(ref ready) = cache.translation
                    && (cache.translation_fail_until == 0 || now < cache.translation_fail_until)
                {
                    return ready.clone();
                }
                if !cache.translation_loading {
                    cache.translation_loading = true;
                    cache.translation_req_id += 1;
                    Some(cache.translation_req_id)
                } else {
                    return cache.translation.clone().unwrap_or_else(|| {
                        LyricsPayload::loading(Some(target_lang.clone()), Some(target_lang.clone()))
                    });
                }
            }
        };

        if let Some(req_id) = spawn_req {
            let transformer = Arc::clone(&self.transformer);
            let cache = Arc::clone(&self.cache);
            let wake = Arc::clone(&self.wake);
            let http = self.http.clone();
            let tid = track_id.to_string();
            let base_owned = base_lyrics.clone();
            let mode_owned = mode.as_str().to_string();
            let tl_owned = target_lang.clone();
            let mode_key_owned = next_mode_key;
            tokio::spawn(async move {
                let outcome = transformer
                    .lock()
                    .await
                    .transform_lyrics(&http, &tid, &base_owned, &mode_owned, &tl_owned)
                    .await;
                {
                    let mut c = cache.lock().unwrap();
                    if c.mode_key.as_deref() != Some(mode_key_owned.as_str()) {
                        return;
                    }
                    let quota = outcome.quotafinished.unwrap_or(false);
                    if is_romaji {
                        if c.romaji_req_id != req_id {
                            return;
                        }
                        c.romaji_loading = false;
                        c.romaji_fail_until = if quota { now_ms() + RETRY_COOLDOWN_MS } else { 0 };
                        c.romaji = Some(outcome);
                    } else {
                        if c.translation_req_id != req_id
                            || c.translation_lang.as_deref() != Some(tl_owned.as_str())
                        {
                            return;
                        }
                        c.translation_loading = false;
                        c.translation_fail_until =
                            if quota { now_ms() + RETRY_COOLDOWN_MS } else { 0 };
                        c.translation = Some(outcome);
                    }
                }
                wake.notify_one();
            });
        }

        if is_romaji {
            build_romaji_lyrics(base_lyrics)
        } else {
            LyricsPayload::loading(Some(target_lang.clone()), Some(target_lang))
        }
    }
}

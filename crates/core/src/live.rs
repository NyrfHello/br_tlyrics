use std::time::{Duration, Instant};

use crate::shared::compact_cjk_spaces;
use crate::{LyricsPayload, Paragraph};

pub const MUSIC_NOTE: &str = "♫";
const LONG_GAP_MS: u64 = 5000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdleMode {
    Title,
    Dots,
    Note,
}

impl IdleMode {
    pub fn next(self) -> Self {
        match self {
            Self::Title => Self::Dots,
            Self::Dots => Self::Note,
            Self::Note => Self::Title,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::Dots => "...",
            Self::Note => "note",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextMode {
    Normal,
    Romaji,
    Translation,
}

impl TextMode {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Normal => "normal",
            Self::Romaji => "romaji",
            Self::Translation => "translation",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Normal => Self::Romaji,
            Self::Romaji => Self::Translation,
            Self::Translation => Self::Normal,
        }
    }
}

#[derive(Debug, Clone)]
pub struct LiveSnapshot {
    pub seq: u64,
    pub read_ms: u64,
    pub has_player: bool,
    pub is_playing: bool,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub precise: bool,
    pub track_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub lyrics: Option<LyricsPayload>,
}

impl LiveSnapshot {
    pub fn no_player(seq: u64) -> Self {
        Self {
            seq,
            read_ms: 0,
            has_player: false,
            is_playing: false,
            position_ms: 0,
            duration_ms: 0,
            precise: false,
            track_id: None,
            title: String::new(),
            artist: String::new(),
            lyrics: None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct LiveDisplay {
    pub base_source: String,
    pub hud_track: String,
    pub text: String,
    pub single: bool,
    pub block_key: Option<String>,
    pub progress: Option<f64>,
    pub playing: bool,
    pub text_mode: Option<String>,
    pub target_lang: Option<String>,
    pub quota_finished: bool,
    pub transitioning: bool,
    pub next_change_ms: Option<u64>,
}

pub struct LiveTracker {
    state: Option<LiveSnapshot>,
    track_id: Option<String>,
    last_ready_track_id: Option<String>,
    last_ready_lyrics: Option<LyricsPayload>,
    pos_ms: f64,
    synced_at: Instant,
    last_raw_pos: Option<u64>,
    last_fresh_tick_at: Instant,
    last_seq: u64,
}

impl Default for LiveTracker {
    fn default() -> Self {
        Self::new()
    }
}

impl LiveTracker {
    pub fn new() -> Self {
        let now = Instant::now();
        Self {
            state: None,
            track_id: None,
            last_ready_track_id: None,
            last_ready_lyrics: None,
            pos_ms: 0.0,
            synced_at: now,
            last_raw_pos: None,
            last_fresh_tick_at: now,
            last_seq: 0,
        }
    }

    pub fn has_player(&self) -> bool {
        self.state.as_ref().is_some_and(|s| s.has_player)
    }

    pub fn current_track_id(&self) -> &str {
        self.state
            .as_ref()
            .filter(|s| s.has_player)
            .and_then(|s| s.track_id.as_deref())
            .unwrap_or("")
    }

    fn position_ms(&self, now: Instant) -> f64 {
        let Some(ref st) = self.state else {
            return 0.0;
        };
        if !st.is_playing {
            return self.pos_ms;
        }
        let passed = now.saturating_duration_since(self.synced_at).as_secs_f64() * 1000.0;
        self.pos_ms + passed
    }

    fn remember_ready(&mut self, track_id: &str, lyrics: Option<&LyricsPayload>) {
        if self.last_ready_track_id.as_deref() != Some(track_id) {
            self.last_ready_track_id = Some(track_id.to_string());
            self.last_ready_lyrics = None;
        }
        if let Some(l) = lyrics
            && l.status == "ready"
        {
            self.last_ready_lyrics = Some(l.clone());
        }
    }

    pub fn apply_snapshot(&mut self, next: LiveSnapshot) {
        self.apply_snapshot_at(next, Instant::now());
    }

    pub fn apply_snapshot_at(&mut self, next: LiveSnapshot, now: Instant) {
        if next.seq < self.last_seq {
            return;
        }
        self.last_seq = next.seq;

        if !next.has_player {
            self.track_id = None;
            self.last_ready_track_id = None;
            self.last_ready_lyrics = None;
            self.pos_ms = 0.0;
            self.last_raw_pos = None;
            self.state = Some(next);
            self.synced_at = now;
            return;
        }

        let next_tid = next.track_id.clone().unwrap_or_default();
        let same_playing = self.track_id.as_deref() == Some(next_tid.as_str())
            && self.state.as_ref().is_some_and(|s| s.is_playing)
            && next.is_playing;

        let is_dup_tick = !next.precise
            && same_playing
            && next.position_ms > 0
            && self.last_raw_pos == Some(next.position_ms)
            && now.saturating_duration_since(self.last_fresh_tick_at) < Duration::from_millis(450);

        if is_dup_tick {
            self.remember_ready(&next_tid, next.lyrics.as_ref());
            self.state = Some(next);
            return;
        }

        let mut server_pos = next.position_ms as f64;
        if next.is_playing {
            server_pos += next.read_ms.min(250) as f64;
        }
        let predicted = if self.has_player() {
            self.position_ms(now)
        } else {
            server_pos
        };
        let drift = server_pos - predicted;

        self.pos_ms = if next.precise {
            if !same_playing || drift.abs() >= 150.0 {
                server_pos
            } else if drift.abs() > 40.0 {
                predicted + drift * 0.5
            } else {
                predicted
            }
        } else if !same_playing || drift.abs() >= 600.0 {
            server_pos
        } else if drift > 180.0 {
            predicted + drift * 0.35
        } else if drift < -280.0 {
            predicted + drift * 0.2
        } else {
            predicted
        };

        self.remember_ready(&next_tid, next.lyrics.as_ref());
        self.track_id = Some(next_tid);
        self.last_raw_pos = Some(next.position_ms);
        self.last_fresh_tick_at = now;
        self.state = Some(next);
        self.synced_at = now;
    }

    pub fn display(&self, now: Instant, idle_mode: IdleMode, sync_offset_ms: i64) -> Option<LiveDisplay> {
        let st = self.state.as_ref()?;
        if !st.has_player {
            return None;
        }
        let pos_ms = (self.position_ms(now) + sync_offset_ms as f64).max(0.0).round() as u64;
        let progress = if st.duration_ms > 0 {
            Some((pos_ms as f64 / st.duration_ms as f64).clamp(0.0, 1.0))
        } else {
            None
        };
        let playing = st.is_playing;
        let show_title = idle_mode == IdleMode::Title;
        let fallback = if idle_mode == IdleMode::Dots {
            "..."
        } else {
            MUSIC_NOTE
        };
        let hud_track = if show_title && !st.title.is_empty() {
            if st.artist.is_empty() {
                st.title.clone()
            } else {
                format!("{} — {}", st.title, st.artist)
            }
        } else {
            String::new()
        };

        let raw = st.lyrics.as_ref();
        let track_id = st.track_id.as_deref().unwrap_or("");
        let is_loading_next = raw.is_some_and(|l| l.status == "loading")
            && self.last_ready_lyrics.is_some()
            && self.last_ready_track_id.as_deref() == Some(track_id);
        let lyrics = if is_loading_next {
            self.last_ready_lyrics.as_ref()
        } else {
            raw
        };

        let Some(lyrics) = lyrics.filter(|l| l.status != "loading") else {
            return Some(LiveDisplay {
                base_source: "loading".to_string(),
                hud_track,
                text: if show_title && !st.title.is_empty() {
                    st.title.clone()
                } else {
                    "loading".to_string()
                },
                single: false,
                block_key: None,
                progress,
                playing,
                text_mode: None,
                target_lang: None,
                quota_finished: false,
                transitioning: false,
                next_change_ms: None,
            });
        };

        if lyrics.status == "none" || lyrics.paragraphs.is_empty() {
            return Some(LiveDisplay {
                base_source: "no lyrics".to_string(),
                hud_track,
                text: fallback.to_string(),
                single: true,
                block_key: None,
                progress,
                playing,
                text_mode: None,
                target_lang: None,
                quota_finished: false,
                transitioning: false,
                next_change_ms: None,
            });
        }

        let mut base_source = lyrics
            .source
            .clone()
            .unwrap_or_else(|| "live".to_string());
        if lyrics.is_wordsynced() {
            base_source.push_str(" · word");
        }
        let text_mode = Some(lyrics.textmode.clone().unwrap_or_else(|| "normal".to_string()));
        let target_lang = lyrics.targetlang.as_ref().map(|s| s.to_lowercase());
        let quota_finished = lyrics.quotafinished.unwrap_or(false);
        let paragraphs = &lyrics.paragraphs;

        if !lyrics.synced {
            let (idx, next_ms) = find_unsynced_paragraph(paragraphs, pos_ms, st.duration_ms);
            let text = paragraphs[idx]
                .words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            return Some(LiveDisplay {
                base_source,
                hud_track,
                text,
                single: false,
                block_key: Some(format!("{track_id}::u::{idx}")),
                progress,
                playing,
                text_mode,
                target_lang,
                quota_finished,
                transitioning: is_loading_next,
                next_change_ms: if playing {
                    next_ms.map(|t| t.saturating_sub(pos_ms))
                } else {
                    None
                },
            });
        }

        if pos_ms < paragraphs[0].startms {
            let wait = paragraphs[0].startms.saturating_sub(pos_ms);
            let (text, single) = if show_title && !st.title.is_empty() {
                (st.title.clone(), false)
            } else {
                (fallback.to_string(), true)
            };
            return Some(LiveDisplay {
                base_source,
                hud_track,
                text,
                single,
                block_key: None,
                progress,
                playing,
                text_mode,
                target_lang,
                quota_finished,
                transitioning: is_loading_next,
                next_change_ms: playing.then_some(wait),
            });
        }

        let mut active_idx = 0usize;
        let mut best_start = paragraphs[0].startms;
        for (i, p) in paragraphs.iter().enumerate().skip(1) {
            if p.startms <= pos_ms && p.startms >= best_start {
                active_idx = i;
                best_start = p.startms;
            }
        }
        let active = &paragraphs[active_idx];
        let next_para = paragraphs.get(active_idx + 1);
        let long_gap =
            next_para.is_none_or(|n| n.startms.saturating_sub(active.endms) >= LONG_GAP_MS);
        if pos_ms > active.endms && long_gap {
            let wait = next_para.map(|n| n.startms.saturating_sub(pos_ms));
            return Some(LiveDisplay {
                base_source,
                hud_track,
                text: fallback.to_string(),
                single: true,
                block_key: None,
                progress,
                playing,
                text_mode,
                target_lang,
                quota_finished,
                transitioning: is_loading_next,
                next_change_ms: if playing { wait } else { None },
            });
        }

        let mut visible = Vec::with_capacity(active.words.len());
        let mut next_event = next_para.map(|n| n.startms);
        if long_gap && active.endms >= pos_ms {
            next_event = Some(next_event.map_or(active.endms + 1, |e| e.min(active.endms + 1)));
        }
        for w in &active.words {
            if w.timems <= pos_ms {
                visible.push(w.text.as_str());
            } else {
                next_event = Some(next_event.map_or(w.timems, |e| e.min(w.timems)));
            }
        }

        if visible.is_empty() {
            let (text, single) = if show_title && !st.title.is_empty() {
                (st.title.clone(), false)
            } else {
                (fallback.to_string(), true)
            };
            return Some(LiveDisplay {
                base_source,
                hud_track,
                text,
                single,
                block_key: None,
                progress,
                playing,
                text_mode,
                target_lang,
                quota_finished,
                transitioning: is_loading_next,
                next_change_ms: if playing {
                    next_event.map(|t| t.saturating_sub(pos_ms))
                } else {
                    None
                },
            });
        }

        let text = compact_cjk_spaces(&visible.join(" "));
        Some(LiveDisplay {
            base_source,
            hud_track,
            text,
            single: false,
            block_key: Some(format!("{track_id}::s::{active_idx}")),
            progress,
            playing,
            text_mode,
            target_lang,
            quota_finished,
            transitioning: is_loading_next,
            next_change_ms: if playing {
                next_event.map(|t| t.saturating_sub(pos_ms))
            } else {
                None
            },
        })
    }
}

fn find_unsynced_paragraph(
    paragraphs: &[Paragraph],
    pos_ms: u64,
    duration_ms: u64,
) -> (usize, Option<u64>) {
    let total_words: usize = paragraphs.iter().map(|p| p.words.len().max(1)).sum();
    let duration = if duration_ms > 0 {
        duration_ms as f64
    } else {
        (total_words * 600) as f64
    };
    let target = ((pos_ms as f64 / duration) * total_words as f64).clamp(0.0, total_words as f64);
    let mut seen = 0usize;
    for (i, p) in paragraphs.iter().enumerate() {
        seen += p.words.len().max(1);
        if target < seen as f64 {
            let next_ms = if i + 1 < paragraphs.len() {
                Some(((seen as f64 / total_words as f64) * duration).ceil() as u64)
            } else {
                None
            };
            return (i, next_ms);
        }
    }
    (paragraphs.len() - 1, None)
}

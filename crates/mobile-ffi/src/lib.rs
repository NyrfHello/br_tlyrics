use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use brtlyrics_core::TrackInfo;
use brtlyrics_core::live::{IdleMode, LiveDisplay, LiveSnapshot, LiveTracker, TextMode};
use brtlyrics_core::session::{SessionContext, fnv1a_hex};
use brtlyrics_core::shared::{http_client_webpki, normalize_target_lang};
use tokio::sync::{Notify, mpsc};

uniffi::setup_scaffolding!();

const WORKER_TICK_MS: u64 = 250;

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileIdleMode {
    Title,
    Dots,
    Note,
}

impl From<MobileIdleMode> for IdleMode {
    fn from(value: MobileIdleMode) -> Self {
        match value {
            MobileIdleMode::Title => Self::Title,
            MobileIdleMode::Dots => Self::Dots,
            MobileIdleMode::Note => Self::Note,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum MobileTextMode {
    Normal,
    Romaji,
    Translation,
}

impl From<MobileTextMode> for TextMode {
    fn from(value: MobileTextMode) -> Self {
        match value {
            MobileTextMode::Normal => Self::Normal,
            MobileTextMode::Romaji => Self::Romaji,
            MobileTextMode::Translation => Self::Translation,
        }
    }
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MobilePlaybackSample {
    pub track_id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub is_playing: bool,
    pub precise: bool,
    pub read_latency_ms: u64,
}

#[derive(Debug, Clone, uniffi::Record)]
pub struct MobileDisplayFrame {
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

impl From<LiveDisplay> for MobileDisplayFrame {
    fn from(d: LiveDisplay) -> Self {
        Self {
            base_source: d.base_source,
            hud_track: d.hud_track,
            text: d.text,
            single: d.single,
            block_key: d.block_key,
            progress: d.progress,
            playing: d.playing,
            text_mode: d.text_mode,
            target_lang: d.target_lang,
            quota_finished: d.quota_finished,
            transitioning: d.transitioning,
            next_change_ms: d.next_change_ms,
        }
    }
}

enum EngineCmd {
    UpdatePlayback(Option<MobilePlaybackSample>),
    SetMode { mode: TextMode, target_lang: String },
    Shutdown,
}

#[derive(uniffi::Object)]
pub struct LyricsEngine {
    tx: mpsc::UnboundedSender<EngineCmd>,
    tracker: Arc<Mutex<LiveTracker>>,
}

impl LyricsEngine {
    fn new_with_client(http: brtlyrics_core::HttpClient) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<EngineCmd>();
        let tracker = Arc::new(Mutex::new(LiveTracker::new()));
        let tracker_bg = Arc::clone(&tracker);

        std::thread::Builder::new()
            .name("brtlyrics-mobile-bg".to_string())
            .spawn(move || {
                // Single-threaded Tokio runtime keeps background thread stack RAM minimal.
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("failed to start mobile async runtime");

                rt.block_on(async move {
                    let wake = Arc::new(Notify::new());
                    let ctx = SessionContext::new(http, Arc::clone(&wake));
                    let mut current: Option<(MobilePlaybackSample, Instant)> = None;
                    let mut mode = TextMode::Normal;
                    let mut target_lang = "en".to_string();

                    loop {
                        while let Ok(cmd) = rx.try_recv() {
                            match cmd {
                                EngineCmd::UpdatePlayback(sample) => {
                                    current = sample.map(|s| (s, Instant::now()));
                                }
                                EngineCmd::SetMode {
                                    mode: m,
                                    target_lang: tl,
                                } => {
                                    mode = m;
                                    target_lang = normalize_target_lang(&tl);
                                }
                                EngineCmd::Shutdown => return,
                            }
                        }

                        let seq = ctx.next_seq();
                        let snapshot = match current.as_ref() {
                            None => LiveSnapshot::no_player(seq),
                            Some((sample, captured_at)) => {
                                let track = TrackInfo {
                                    id: sample.track_id.clone(),
                                    title: sample.title.clone(),
                                    artist: sample.artist.clone(),
                                    album: sample.album.clone(),
                                    filepath: None,
                                };
                                let raw_lyrics = ctx.resolve_lyrics(
                                    &track,
                                    sample.duration_ms,
                                    sample.is_playing,
                                );
                                let lyrics = ctx.resolve_mode(
                                    &track.id,
                                    &raw_lyrics,
                                    mode,
                                    &target_lang,
                                );
                                let elapsed_ms = if sample.is_playing {
                                    captured_at.elapsed().as_millis() as u64
                                } else {
                                    0
                                };
                                LiveSnapshot {
                                    seq,
                                    read_ms: sample.read_latency_ms / 2,
                                    has_player: true,
                                    is_playing: sample.is_playing,
                                    position_ms: sample.position_ms.saturating_add(elapsed_ms),
                                    duration_ms: sample.duration_ms,
                                    precise: sample.precise,
                                    track_id: Some(fnv1a_hex(&sample.track_id)),
                                    title: sample.title.clone(),
                                    artist: sample.artist.clone(),
                                    lyrics: Some(lyrics),
                                }
                            }
                        };
                        tracker_bg.lock().unwrap().apply_snapshot(snapshot);

                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_millis(WORKER_TICK_MS)) => {}
                            _ = wake.notified() => {}
                            cmd = rx.recv() => match cmd {
                                Some(EngineCmd::UpdatePlayback(sample)) => {
                                    current = sample.map(|s| (s, Instant::now()));
                                }
                                Some(EngineCmd::SetMode { mode: m, target_lang: tl }) => {
                                    mode = m;
                                    target_lang = normalize_target_lang(&tl);
                                }
                                Some(EngineCmd::Shutdown) | None => return,
                            }
                        }
                    }
                });
            })
            .expect("failed to spawn mobile worker thread");

        Self { tx, tracker }
    }
}

impl Default for LyricsEngine {
    fn default() -> Self {
        Self::new_with_client(http_client_webpki())
    }
}

#[uniffi::export]
impl LyricsEngine {
    #[uniffi::constructor]
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn update_playback(&self, sample: Option<MobilePlaybackSample>) {
        let _ = self.tx.send(EngineCmd::UpdatePlayback(sample));
    }

    pub fn set_mode(&self, mode: MobileTextMode, target_lang: String) {
        let _ = self.tx.send(EngineCmd::SetMode {
            mode: mode.into(),
            target_lang,
        });
    }

    pub fn poll_display(
        &self,
        idle_mode: MobileIdleMode,
        sync_offset_ms: i64,
    ) -> Option<MobileDisplayFrame> {
        self.tracker
            .lock()
            .unwrap()
            .display(Instant::now(), idle_mode.into(), sync_offset_ms)
            .map(Into::into)
    }

    pub fn current_track_id(&self) -> Option<String> {
        let tid = self.tracker.lock().unwrap().current_track_id().to_string();
        (!tid.is_empty()).then_some(tid)
    }

    pub fn shutdown(&self) {
        let _ = self.tx.send(EngineCmd::Shutdown);
    }
}

#[uniffi::export]
pub fn create_engine() -> Arc<LyricsEngine> {
    LyricsEngine::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mobile_engine_tracks_empty_state_and_shuts_down_cleanly() {
        let engine = create_engine();
        assert!(engine.poll_display(MobileIdleMode::Title, 0).is_none());
        assert!(engine.current_track_id().is_none());

        engine.update_playback(Some(MobilePlaybackSample {
            track_id: "spotify::empty".to_string(),
            title: String::new(),
            artist: String::new(),
            album: String::new(),
            position_ms: 0,
            duration_ms: 120_000,
            is_playing: false,
            precise: true,
            read_latency_ms: 0,
        }));

        let deadline = Instant::now() + Duration::from_secs(2);
        let mut seen = None;
        while Instant::now() < deadline {
            if let Some(frame) = engine.poll_display(MobileIdleMode::Note, 0) {
                seen = Some(frame);
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }

        let frame = seen.expect("engine should publish display frame");
        assert_eq!(frame.base_source, "no lyrics");
        assert_eq!(frame.text, "♫");
        assert!(frame.single);
        assert!(engine.current_track_id().is_some());

        engine.update_playback(None);
        let clear_deadline = Instant::now() + Duration::from_secs(2);
        while Instant::now() < clear_deadline {
            if engine.poll_display(MobileIdleMode::Note, 0).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(15));
        }
        assert!(engine.poll_display(MobileIdleMode::Note, 0).is_none());
        engine.shutdown();
    }
}

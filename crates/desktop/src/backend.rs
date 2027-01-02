use std::sync::{Arc, Mutex};
use std::time::Duration;

use brtlyrics_core::live::{LiveSnapshot, TextMode};
use brtlyrics_core::session::{SessionContext, fnv1a_hex};
use brtlyrics_core::shared::http_client;
use brtlyrics_desktop_media::{MediaControl, PlaybackStatus, PlatformMedia};
use tokio::sync::{Notify, mpsc};
use winit::event_loop::EventLoopProxy;

const POLL_MS: u64 = 200;

pub enum BackendCmd {
    Control(MediaControl),
    SetMode { mode: TextMode, target_lang: String },
    Wake,
    Shutdown,
}

pub struct BackendHandle {
    tx: mpsc::UnboundedSender<BackendCmd>,
    latest: Arc<Mutex<Option<LiveSnapshot>>>,
}

impl BackendHandle {
    pub fn spawn(proxy: EventLoopProxy<()>) -> Self {
        let (tx, mut rx) = mpsc::unbounded_channel::<BackendCmd>();
        let latest = Arc::new(Mutex::new(None));
        let latest_bg = Arc::clone(&latest);

        std::thread::Builder::new()
            .name("brtlyrics-bg".to_string())
            .spawn(move || {
                // Single-threaded Tokio runtime keeps background thread stack RAM minimal.
                let rt = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                    .expect("failed to start async runtime");

                rt.block_on(async move {
                    let wake = Arc::new(Notify::new());
                    let ctx = SessionContext::new(http_client(), Arc::clone(&wake));
                    let mut media = PlatformMedia::new();
                    let mut mode = TextMode::Normal;
                    let mut target_lang = "en".to_string();

                    loop {
                        while let Ok(cmd) = rx.try_recv() {
                            match cmd {
                                BackendCmd::Control(action) => {
                                    let _ = media.control(action).await;
                                }
                                BackendCmd::SetMode { mode: m, target_lang: tl } => {
                                    mode = m;
                                    target_lang = tl;
                                }
                                BackendCmd::Wake => {}
                                BackendCmd::Shutdown => return,
                            }
                        }

                        let active = media.read_active().await;
                        let seq = ctx.next_seq();
                        let snapshot = match active {
                            None => LiveSnapshot::no_player(seq),
                            Some(snap) => {
                                let is_playing = snap.status == PlaybackStatus::Playing;
                                let raw_lyrics = ctx.resolve_lyrics(
                                    &snap.track,
                                    snap.duration_ms,
                                    is_playing,
                                );
                                let lyrics = ctx.resolve_mode(
                                    &snap.track.id,
                                    &raw_lyrics,
                                    mode,
                                    &target_lang,
                                );
                                let age_ms = snap.captured_at.elapsed().as_millis() as u64;
                                LiveSnapshot {
                                    seq,
                                    read_ms: (snap.read_latency_ms / 2) + age_ms,
                                    has_player: true,
                                    is_playing,
                                    position_ms: snap.position_ms,
                                    duration_ms: snap.duration_ms,
                                    precise: snap.precise,
                                    track_id: Some(fnv1a_hex(&snap.track.id)),
                                    title: snap.track.title,
                                    artist: snap.track.artist,
                                    lyrics: Some(lyrics),
                                }
                            }
                        };

                        *latest_bg.lock().unwrap() = Some(snapshot);
                        let _ = proxy.send_event(());

                        tokio::select! {
                            _ = tokio::time::sleep(Duration::from_millis(POLL_MS)) => {}
                            _ = wake.notified() => {}
                            cmd = rx.recv() => match cmd {
                                Some(BackendCmd::Control(action)) => {
                                    let _ = media.control(action).await;
                                }
                                Some(BackendCmd::SetMode { mode: m, target_lang: tl }) => {
                                    mode = m;
                                    target_lang = tl;
                                }
                                Some(BackendCmd::Wake) => {}
                                Some(BackendCmd::Shutdown) | None => return,
                            }
                        }
                    }
                });
            })
            .expect("failed to spawn background thread");

        Self { tx, latest }
    }

    pub fn take_snapshot(&self) -> Option<LiveSnapshot> {
        self.latest.lock().unwrap().take()
    }

    pub fn send(&self, cmd: BackendCmd) {
        let _ = self.tx.send(cmd);
    }
}

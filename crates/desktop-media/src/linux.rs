use std::collections::HashMap;
use std::io::ErrorKind;
use std::time::{Duration, Instant};

use brtlyrics_core::TrackInfo;
use tokio::process::Command;
use tokio::task::JoinSet;
use zbus::{Connection, OwnedVariant};

use crate::{
    ControlResult, MediaControl, MediaSnapshot, PlaybackStatus, convert_micros_to_ms,
    safe_file_path, select_active_player,
};

const MPRIS_PREFIX: &str = "org.mpris.MediaPlayer2.";
const MPRIS_PATH: &str = "/org/mpris/MediaPlayer2";
const MPRIS_PLAYER_IFACE: &str = "org.mpris.MediaPlayer2.Player";
const SEEK_STEP_MICROS: i64 = 5_000_000;

pub struct LinuxMedia {
    conn: Option<Connection>,
    last_player: Option<String>,
    audtool_missing: bool,
}

impl LinuxMedia {
    pub fn new() -> Self {
        Self {
            conn: None,
            last_player: None,
            audtool_missing: false,
        }
    }

    async fn connection(&mut self) -> Option<Connection> {
        if let Some(ref conn) = self.conn {
            return Some(conn.clone());
        }
        let conn = tokio::time::timeout(Duration::from_millis(1000), Connection::session())
            .await
            .ok()?
            .ok()?;
        self.conn = Some(conn.clone());
        Some(conn)
    }

    async fn list_mpris_buses(&self, conn: &Connection) -> Result<Vec<String>, zbus::Error> {
        let reply = tokio::time::timeout(
            Duration::from_millis(1000),
            conn.call_method(
                Some("org.freedesktop.DBus"),
                "/org/freedesktop/DBus",
                Some("org.freedesktop.DBus"),
                "ListNames",
                &(),
            ),
        )
        .await
        .map_err(|_| zbus::Error::InputOutput(std::io::Error::new(ErrorKind::TimedOut, "ListNames timeout").into()))??;

        let names: Vec<String> = reply.body().deserialize()?;
        Ok(names
            .into_iter()
            .filter(|n| n.starts_with(MPRIS_PREFIX))
            .collect())
    }

    async fn read_audtool_position(
        filepath: Option<&str>,
        status: PlaybackStatus,
        duration_ms: u64,
    ) -> Result<Option<(u64, Instant, u64)>, bool> {
        let Some(fp) = filepath else {
            return Ok(None);
        };
        if !matches!(status, PlaybackStatus::Playing | PlaybackStatus::Paused) {
            return Ok(None);
        }

        let started_at = Instant::now();
        let output = match tokio::time::timeout(
            Duration::from_millis(500),
            Command::new("audtool")
                .args([
                    "--current-song-filename",
                    "--current-song-output-length-frames",
                    "--playback-status",
                ])
                .output(),
        )
        .await
        {
            Ok(Ok(out)) if out.status.success() => out,
            Ok(Err(err)) if err.kind() == ErrorKind::NotFound => return Err(true),
            _ => return Ok(None),
        };
        let captured_at = Instant::now();
        let stdout = String::from_utf8_lossy(&output.stdout);
        let trimmed = stdout.strip_suffix("\r\n").or_else(|| stdout.strip_suffix('\n')).unwrap_or(&stdout);
        let parts: Vec<&str> = trimmed.split('\n').map(|s| s.trim_end_matches('\r')).collect();
        if parts.len() != 3 {
            return Ok(None);
        }
        if parts[0] != fp || !parts[2].trim().eq_ignore_ascii_case(status.as_str()) {
            return Ok(None);
        }
        let raw_ms = parts[1].trim();
        if raw_ms.is_empty() || !raw_ms.bytes().all(|b| b.is_ascii_digit()) {
            return Ok(None);
        }
        let Ok(position_ms) = raw_ms.parse::<u64>() else {
            return Ok(None);
        };
        if duration_ms > 0 && position_ms > duration_ms.saturating_add(1000) {
            return Ok(None);
        }
        let latency_ms = captured_at.duration_since(started_at).as_millis() as u64;
        Ok(Some((position_ms, captured_at, latency_ms)))
    }

    async fn read_player_info(
        conn: Connection,
        bus_name: String,
        audtool_missing: bool,
    ) -> (Option<MediaSnapshot>, bool) {
        let player_name = bus_name
            .strip_prefix(MPRIS_PREFIX)
            .unwrap_or(&bus_name)
            .to_string();

        let started_at = Instant::now();
        let reply = match tokio::time::timeout(
            Duration::from_millis(1200),
            conn.call_method(
                Some(bus_name.as_str()),
                MPRIS_PATH,
                Some("org.freedesktop.DBus.Properties"),
                "GetAll",
                &(MPRIS_PLAYER_IFACE,),
            ),
        )
        .await
        {
            Ok(Ok(r)) => r,
            _ => return (None, false),
        };
        let captured_at = Instant::now();
        let read_latency_ms = captured_at.duration_since(started_at).as_millis() as u64;

        let props: HashMap<String, OwnedVariant> = match reply.body().deserialize() {
            Ok(m) => m,
            Err(_) => return (None, false),
        };

        let status = props
            .get("PlaybackStatus")
            .and_then(|v| String::try_from(v.try_clone().ok()?).ok())
            .map(|s| PlaybackStatus::from_mpris(&s))
            .unwrap_or(PlaybackStatus::Stopped);

        let mut position_ms = props
            .get("Position")
            .and_then(owned_to_i64)
            .map(convert_micros_to_ms)
            .unwrap_or(0);

        let metadata: HashMap<String, OwnedVariant> = props
            .get("Metadata")
            .and_then(|v| HashMap::try_from(v.try_clone().ok()?).ok())
            .unwrap_or_default();

        let duration_ms = metadata
            .get("mpris:length")
            .and_then(owned_to_i64)
            .map(convert_micros_to_ms)
            .unwrap_or(0);

        let title = meta_string(&metadata, "xesam:title").unwrap_or_default();
        let artist = meta_artist(&metadata).unwrap_or_default();
        let album = meta_string(&metadata, "xesam:album").unwrap_or_default();
        let url = meta_string(&metadata, "xesam:url").unwrap_or_default();
        let filepath = safe_file_path(&url);

        if title.is_empty() && filepath.is_none() {
            return (None, false);
        }

        let mut final_captured_at = captured_at;
        let mut final_latency_ms = read_latency_ms;
        let mut precise = false;
        let mut marked_missing = false;

        if !audtool_missing && (player_name == "audacious" || player_name.starts_with("audacious.")) {
            match Self::read_audtool_position(filepath.as_deref(), status, duration_ms).await {
                Ok(Some((exact_ms, exact_at, exact_lat))) => {
                    position_ms = exact_ms;
                    final_captured_at = exact_at;
                    final_latency_ms = exact_lat;
                    precise = true;
                }
                Err(true) => marked_missing = true,
                Ok(None) | Err(false) => {}
            }
        }

        let track_id = if !url.is_empty() {
            format!("{url}::{artist}::{title}")
        } else {
            format!("{artist}::{title}::{album}")
        };

        (
            Some(MediaSnapshot {
                player: player_name,
                status,
                position_ms,
                duration_ms,
                precise,
                read_latency_ms: final_latency_ms,
                captured_at: final_captured_at,
                track: TrackInfo {
                    id: track_id,
                    title,
                    artist,
                    album,
                    filepath,
                },
            }),
            marked_missing,
        )
    }

    pub async fn read_active(&mut self) -> Option<MediaSnapshot> {
        let conn = self.connection().await?;
        let buses = match self.list_mpris_buses(&conn).await {
            Ok(b) => b,
            Err(_) => {
                self.conn = None;
                self.last_player = None;
                return None;
            }
        };
        if buses.is_empty() {
            self.last_player = None;
            return None;
        }

        let mut set = JoinSet::new();
        for bus in buses {
            let c = conn.clone();
            let missing = self.audtool_missing;
            set.spawn(Self::read_player_info(c, bus, missing));
        }

        let mut infos = Vec::new();
        while let Some(joined) = set.join_next().await {
            if let Ok((maybe_info, missing)) = joined {
                if missing {
                    self.audtool_missing = true;
                }
                if let Some(info) = maybe_info {
                    infos.push(info);
                }
            }
        }

        let chosen = select_active_player(infos, self.last_player.as_deref());
        self.last_player = chosen.as_ref().map(|c| c.player.clone());
        chosen
    }

    async fn send_control(&self, conn: &Connection, player_name: &str, action: MediaControl) -> Result<(), zbus::Error> {
        let bus = format!("{MPRIS_PREFIX}{player_name}");
        let res = tokio::time::timeout(Duration::from_millis(1200), async {
            match action {
                MediaControl::Toggle => {
                    conn.call_method(Some(bus.as_str()), MPRIS_PATH, Some(MPRIS_PLAYER_IFACE), "PlayPause", &()).await
                }
                MediaControl::Next => {
                    conn.call_method(Some(bus.as_str()), MPRIS_PATH, Some(MPRIS_PLAYER_IFACE), "Next", &()).await
                }
                MediaControl::Prev => {
                    conn.call_method(Some(bus.as_str()), MPRIS_PATH, Some(MPRIS_PLAYER_IFACE), "Previous", &()).await
                }
                MediaControl::Back => {
                    conn.call_method(Some(bus.as_str()), MPRIS_PATH, Some(MPRIS_PLAYER_IFACE), "Seek", &(-SEEK_STEP_MICROS,)).await
                }
                MediaControl::Forward => {
                    conn.call_method(Some(bus.as_str()), MPRIS_PATH, Some(MPRIS_PLAYER_IFACE), "Seek", &(SEEK_STEP_MICROS,)).await
                }
            }
        })
        .await
        .map_err(|_| zbus::Error::InputOutput(std::io::Error::new(ErrorKind::TimedOut, "control timeout").into()))?;
        res?;
        Ok(())
    }

    pub async fn control(&mut self, action: MediaControl) -> ControlResult {
        let target = match self.last_player.clone() {
            Some(name) => name,
            None => match self.read_active().await {
                Some(active) => active.player,
                None => return ControlResult::NotFound,
            },
        };
        let Some(conn) = self.connection().await else {
            return ControlResult::Failed("session dbus unavailable".to_string());
        };
        match self.send_control(&conn, &target, action).await {
            Ok(()) => ControlResult::Ok,
            Err(first_err) => {
                self.last_player = None;
                let Some(rediscovered) = self.read_active().await else {
                    return ControlResult::NotFound;
                };
                if rediscovered.player != target {
                    return match self.send_control(&conn, &rediscovered.player, action).await {
                        Ok(()) => ControlResult::Ok,
                        Err(e) => ControlResult::Failed(e.to_string()),
                    };
                }
                ControlResult::Failed(first_err.to_string())
            }
        }
    }
}

fn owned_to_i64(val: &OwnedVariant) -> Option<i64> {
    if let Ok(v) = i64::try_from(val.try_clone().ok()?) {
        return Some(v);
    }
    if let Ok(v) = u64::try_from(val.try_clone().ok()?) {
        return i64::try_from(v).ok();
    }
    if let Ok(v) = i32::try_from(val.try_clone().ok()?) {
        return Some(i64::from(v));
    }
    if let Ok(v) = u32::try_from(val.try_clone().ok()?) {
        return Some(i64::from(v));
    }
    None
}

fn meta_string(metadata: &HashMap<String, OwnedVariant>, key: &str) -> Option<String> {
    let val = metadata.get(key)?;
    String::try_from(val.try_clone().ok()?).ok()
}

fn meta_artist(metadata: &HashMap<String, OwnedVariant>) -> Option<String> {
    let val = metadata.get("xesam:artist")?;
    if let Ok(list) = Vec::<String>::try_from(val.try_clone().ok()?) {
        let joined = list
            .into_iter()
            .filter(|s| !s.trim().is_empty())
            .collect::<Vec<_>>()
            .join(", ");
        if !joined.is_empty() {
            return Some(joined);
        }
    }
    String::try_from(val.try_clone().ok()?).ok()
}

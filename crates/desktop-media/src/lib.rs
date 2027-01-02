use std::time::Instant;

use brtlyrics_core::TrackInfo;
use serde::Serialize;

mod linux;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    Stopped,
}

impl PlaybackStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Playing => "Playing",
            Self::Paused => "Paused",
            Self::Stopped => "Stopped",
        }
    }

    pub fn from_mpris(raw: &str) -> Self {
        match raw {
            "Playing" => Self::Playing,
            "Paused" => Self::Paused,
            _ => Self::Stopped,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MediaControl {
    Toggle,
    Next,
    Prev,
    Back,
    Forward,
}

impl MediaControl {
    pub fn parse_action(action: &str) -> Option<Self> {
        match action {
            "toggle" => Some(Self::Toggle),
            "next" => Some(Self::Next),
            "prev" => Some(Self::Prev),
            "back" => Some(Self::Back),
            "forward" => Some(Self::Forward),
            _ => None,
        }
    }
}

#[derive(Debug, Clone)]
pub struct MediaSnapshot {
    pub player: String,
    pub status: PlaybackStatus,
    pub position_ms: u64,
    pub duration_ms: u64,
    pub precise: bool,
    pub read_latency_ms: u64,
    pub captured_at: Instant,
    pub track: TrackInfo,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ControlResult {
    Ok,
    NotFound,
    Failed(String),
}

/// Convert `file://` URL to a local filesystem path without breaking on bare `%`, `#`, or `?`.
pub fn safe_file_path(file_url: &str) -> Option<String> {
    if !file_url.starts_with("file://") {
        return None;
    }
    let bytes = file_url.as_bytes();
    let mut encoded = String::with_capacity(file_url.len());
    for (i, ch) in file_url.char_indices() {
        match ch {
            '%' => {
                let is_hex_pair = i + 2 < bytes.len()
                    && bytes[i + 1].is_ascii_hexdigit()
                    && bytes[i + 2].is_ascii_hexdigit();
                if is_hex_pair {
                    encoded.push('%');
                } else {
                    encoded.push_str("%25");
                }
            }
            '#' => encoded.push_str("%23"),
            '?' => encoded.push_str("%3F"),
            _ => encoded.push(ch),
        }
    }
    let parsed = url::Url::parse(&encoded).ok()?;
    let path = parsed.to_file_path().ok()?;
    Some(path.to_string_lossy().into_owned())
}

pub fn convert_micros_to_ms(micros: i64) -> u64 {
    if micros <= 0 {
        return 0;
    }
    ((micros as f64) / 1000.0).round() as u64
}

pub fn select_active_player(
    infos: Vec<MediaSnapshot>,
    last_player: Option<&str>,
) -> Option<MediaSnapshot> {
    if infos.is_empty() {
        return None;
    }
    if let Some(last) = last_player
        && let Some(pos) = infos
            .iter()
            .position(|i| i.player == last && i.status == PlaybackStatus::Playing)
    {
        return Some(infos.into_iter().nth(pos).unwrap());
    }
    if let Some(pos) = infos.iter().position(|i| i.status == PlaybackStatus::Playing) {
        return Some(infos.into_iter().nth(pos).unwrap());
    }
    if let Some(last) = last_player
        && let Some(pos) = infos.iter().position(|i| i.player == last)
    {
        return Some(infos.into_iter().nth(pos).unwrap());
    }
    infos.into_iter().next()
}

pub struct PlatformMedia {
    inner: linux::LinuxMedia,
}

impl Default for PlatformMedia {
    fn default() -> Self {
        Self::new()
    }
}

impl PlatformMedia {
    pub fn new() -> Self {
        Self {
            inner: linux::LinuxMedia::new(),
        }
    }

    pub async fn read_active(&mut self) -> Option<MediaSnapshot> {
        self.inner.read_active().await
    }

    pub async fn control(&mut self, action: MediaControl) -> ControlResult {
        self.inner.control(action).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(player: &str, status: PlaybackStatus) -> MediaSnapshot {
        MediaSnapshot {
            player: player.to_string(),
            status,
            position_ms: 0,
            duration_ms: 180_000,
            precise: false,
            read_latency_ms: 1,
            captured_at: Instant::now(),
            track: TrackInfo {
                id: player.to_string(),
                title: "Song".to_string(),
                artist: "Artist".to_string(),
                album: String::new(),
                filepath: None,
            },
        }
    }

    #[test]
    fn safe_file_path_handles_special_chars() {
        assert_eq!(
            safe_file_path("file:///home/u/br#t%20song?100%.flac").as_deref(),
            Some("/home/u/br#t song?100%.flac")
        );
        assert_eq!(safe_file_path("https://example.com/a.mp3"), None);
    }

    #[test]
    fn select_active_player_prefers_last_playing_then_any_playing_then_last() {
        let playing_both = vec![
            snap("spotify", PlaybackStatus::Playing),
            snap("audacious", PlaybackStatus::Playing),
        ];
        assert_eq!(
            select_active_player(playing_both, Some("audacious")).unwrap().player,
            "audacious"
        );

        let switch_to_playing = vec![
            snap("audacious", PlaybackStatus::Paused),
            snap("mpv", PlaybackStatus::Playing),
        ];
        assert_eq!(
            select_active_player(switch_to_playing, Some("audacious")).unwrap().player,
            "mpv"
        );

        let both_paused = vec![
            snap("spotify", PlaybackStatus::Paused),
            snap("audacious", PlaybackStatus::Paused),
        ];
        assert_eq!(
            select_active_player(both_paused, Some("audacious")).unwrap().player,
            "audacious"
        );
    }

    #[test]
    fn control_parsing_and_micros_conversion() {
        assert_eq!(MediaControl::parse_action("toggle"), Some(MediaControl::Toggle));
        assert_eq!(MediaControl::parse_action("stop"), None);
        assert_eq!(convert_micros_to_ms(-50), 0);
        assert_eq!(convert_micros_to_ms(12_345_600), 12_346);
    }
}

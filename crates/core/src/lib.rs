pub mod live;
pub mod lrc;
pub mod lrclib;
pub mod lyrics;
pub mod paragraphs;
pub mod session;
pub mod shared;
pub mod textmodes;
pub mod ttml;

pub use reqwest::Client as HttpClient;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimedWord {
    pub text: String,
    pub timems: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedLine {
    pub timems: u64,
    pub text: String,
    pub timedwords: Option<Vec<TimedWord>>,
    pub endtimems: u64,
    pub blankbefore: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParsedLyrics {
    pub synced: bool,
    pub lines: Vec<ParsedLine>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineSpan {
    pub text: String,
    pub startms: u64,
    pub vocalendms: u64,
    pub nextms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Paragraph {
    pub startms: u64,
    pub endms: u64,
    pub words: Vec<TimedWord>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<Vec<LineSpan>>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricsPayload {
    pub status: String,
    pub source: Option<String>,
    pub synced: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub wordsynced: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coarsesynced: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub textmode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub targetlang: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quotafinished: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ratelimited: Option<bool>,
    pub paragraphs: Vec<Paragraph>,
}

impl LyricsPayload {
    pub fn none() -> Self {
        Self {
            status: "none".to_string(),
            source: None,
            synced: false,
            wordsynced: None,
            coarsesynced: None,
            textmode: None,
            targetlang: None,
            quotafinished: None,
            ratelimited: None,
            paragraphs: Vec::new(),
        }
    }

    pub fn loading(source: Option<String>, targetlang: Option<String>) -> Self {
        Self {
            status: "loading".to_string(),
            source,
            synced: false,
            wordsynced: None,
            coarsesynced: None,
            textmode: None,
            targetlang,
            quotafinished: None,
            ratelimited: None,
            paragraphs: Vec::new(),
        }
    }

    pub fn is_wordsynced(&self) -> bool {
        self.wordsynced.unwrap_or(false)
    }

    pub fn is_coarsesynced(&self) -> bool {
        self.coarsesynced.unwrap_or(false)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TrackInfo {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    #[serde(default)]
    pub filepath: Option<String>,
}

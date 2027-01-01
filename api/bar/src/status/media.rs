//! Media players: their state, and what can be asked of one.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaState {
    pub available: bool,
    pub active_player: Option<String>,
    #[serde(default)]
    pub pinned_player: Option<String>,
    pub players: Vec<MediaPlayer>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MediaControlMode {
    #[default]
    Automatic,
    Tracks,
    Seek,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MediaContentType {
    #[default]
    Unknown,
    Music,
    Podcast,
    Audiobook,
    Video,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum MediaContentTypeSource {
    #[default]
    Unknown,
    Mpris,
    Url,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MediaSourceService {
    Youtube,
    Vimeo,
    Soundcloud,
    Spotify,
    Pocketcasts,
    Audible,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MediaSource {
    pub url: String,
    pub service: Option<MediaSourceService>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaPlayer {
    pub id: String,
    // Internal owner binding; never replace the public MPRIS service ID.
    #[serde(skip)]
    pub owner: String,
    /// Only fields filled by the optional fallback, never MPRIS-owned values.
    #[serde(default)]
    pub metadata_sources: BTreeMap<String, String>,
    pub identity: String,
    pub desktop_entry: String,
    #[serde(default)]
    pub content_type: MediaContentType,
    #[serde(default)]
    pub content_type_source: MediaContentTypeSource,
    #[serde(default)]
    pub source: Option<MediaSource>,
    #[serde(default)]
    pub control_mode: MediaControlMode,
    pub playback_status: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    pub length_us: u64,
    pub position_us: u64,
    pub position_observed_at_unix_ms: u64,
    pub playback_rate: f64,
    #[serde(default)]
    pub can_raise: bool,
    pub can_control: bool,
    pub can_play: bool,
    pub can_pause: bool,
    #[serde(default)]
    pub can_seek: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

/// What [`MediaRequest::operation`] can be. Another word is refused.
pub mod operation {
    // To the player itself.
    pub const PLAY_PAUSE: &str = "play-pause";
    pub const PLAY: &str = "play";
    pub const PAUSE: &str = "pause";
    pub const STOP: &str = "stop";
    pub const NEXT: &str = "next";
    pub const PREVIOUS: &str = "previous";
    /// Show the window of the player.
    pub const RAISE: &str = "raise";
    /// By `offset_seconds` from here, back if negative.
    pub const SEEK: &str = "seek";
    // To the daemon, which remembers it.
    /// Pin `player_id` as the active player.
    pub const SELECT: &str = "select";
    /// Pin the next player.
    pub const CYCLE: &str = "cycle";
    /// Pin none: the daemon chooses.
    pub const AUTOMATIC: &str = "automatic";
    /// Set `mode` for `player_id`.
    pub const SET_MODE: &str = "set-mode";

    pub const ALL: &[&str] = &[
        PLAY_PAUSE, PLAY, PAUSE, STOP, NEXT, PREVIOUS, RAISE, SEEK, SELECT, CYCLE, AUTOMATIC,
        SET_MODE,
    ];
}

// Refusals name this type, so it keeps its name.
#[derive(Debug, Clone, PartialEq, Deserialize, Serialize)]
pub struct MediaRequest {
    /// One of [`operation`].
    pub operation: String,
    /// Without one, the active player.
    #[serde(default)]
    pub player_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_seconds: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mode: Option<MediaControlMode>,
}

/// What was done, and with which player.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Operation {
    pub operation: String,
    /// `None` only when a choice left no active player.
    pub player_id: Option<String>,
    /// With [`operation::SEEK`].
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset_seconds: Option<i64>,
    /// With the operations that are the daemon's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub media: Option<MediaState>,
}

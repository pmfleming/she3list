//! Media players: their state, what can be asked of one, and which of them the bar shows.
use serde::{Deserialize, Serialize};
use shelllist_daemon_core::MethodPolicy;

use super::{effect, examples};
use crate::published::Published;

/// More players than that are not told. One that plays is never among those.
pub const MOST_PLAYERS: u32 = 32;
/// A longer title, or another text of a player, is cut there.
pub const MOST_TEXT: u32 = 4096;
/// A picture with a longer address is not told. The address can be the picture itself.
pub const MOST_ART: u32 = 256 * 1024;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaState {
    pub available: bool,
    /// The one that the bar shows, and that is asked when a caller names none.
    pub active_player: Option<String>,
    /// The one that somebody has chosen, as long as it is there.
    pub pinned_player: Option<String>,
    pub players: Vec<MediaPlayer>,
    pub error: Option<String>,
}

/// What the two buttons beside the play button do.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaControlMode {
    /// What fits the content.
    #[default]
    Automatic,
    Tracks,
    Seek,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaContentType {
    #[default]
    Unknown,
    Music,
    Podcast,
    Audiobook,
    Video,
}

/// Who said of which type the content is.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum MediaContentTypeSource {
    #[default]
    Unknown,
    /// The player.
    Mpris,
    /// The address of the content.
    Url,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum PlaybackStatus {
    Playing,
    Paused,
    /// Also when the player does not say.
    #[default]
    Stopped,
}

/// What a player did not say, and the daemon looked up at the service.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LookedUp {
    Title,
    Artist,
    Artwork,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct MediaPlayer {
    /// Its name on the session bus.
    pub id: String,
    pub identity: String,
    pub desktop_entry: String,
    pub content_type: MediaContentType,
    pub content_type_source: MediaContentTypeSource,
    pub source: Option<MediaSource>,
    pub control_mode: MediaControlMode,
    pub playback_status: PlaybackStatus,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub art_url: String,
    /// What of these the player itself did not say.
    pub looked_up: Vec<LookedUp>,
    pub length_us: u64,
    pub position_us: u64,
    /// When it was there. It goes on from there at `playback_rate`.
    pub position_observed_at_unix_ms: u64,
    pub playback_rate: f64,
    /// Its window can be shown.
    pub can_raise: bool,
    pub can_control: bool,
    pub can_play: bool,
    pub can_pause: bool,
    pub can_seek: bool,
    pub can_next: bool,
    pub can_previous: bool,
}

/// What a player is to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Action {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
    /// Show the window of the player.
    Raise,
    /// From where it is, and back if this is less than zero. At most a day.
    Seek {
        seconds: i64,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operation {
    /// Without one, the active player.
    pub player_id: Option<String>,
    pub action: Action,
}

/// The player that did it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Operated {
    pub player_id: String,
}

/// Which player the bar shows. The daemon remembers it as long as that player is there.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Choice {
    /// Of [`MediaState::players`].
    Player(String),
    /// The one after the active player.
    Next,
    /// The daemon chooses: the one that began to play last.
    Automatic,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModeRequest {
    pub player_id: String,
    pub mode: MediaControlMode,
}

/// Why no player did it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotOperated {
    /// This one is not there any more, or there is none.
    NoPlayer,
    /// It cannot do this.
    NotAble,
    /// The player itself said no.
    Rejected,
}

/// Why the bar shows the same as before.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotChosen {
    /// It is not there any more.
    NoPlayer,
    /// There are not two to choose from.
    NoOther,
}

const EFFECT: MethodPolicy = effect("media");

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::BarDaemon];
    table: 18;
    methods {
        Operate {
            name: "media.operation", params: Operation, result: Operated, refuses: NotOperated,
            handler: operate, policy: EFFECT,
            example: Operation {
                player_id: Some("org.mpris.MediaPlayer2.example".into()),
                action: Action::Seek { seconds: -10 },
            },
            result_example: Operated { player_id: "org.mpris.MediaPlayer2.example".into() },
        }
        Choose {
            name: "media.choose", params: Choice, result: MediaState, refuses: NotChosen,
            handler: choose, policy: EFFECT, example: Choice::Next,
            result_example: examples::media(),
        }
        SetMode {
            name: "media.setMode", params: ModeRequest, result: MediaState, refuses: NotChosen,
            handler: set_mode, policy: EFFECT,
            example: ModeRequest {
                player_id: "org.mpris.MediaPlayer2.example".into(),
                mode: MediaControlMode::Seek,
            },
        }
    }
    streams {
        MediaChanged {
            name: "media.changed", state: Published<MediaState>, handler: media_changed,
            example: Published::example(examples::media()),
        }
    }
}

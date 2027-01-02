//! Made-up values with every optional part present and hardly two numbers alike.
//!
//! Every field is written out, without `..Default::default()`: a state that gets a field
//! has to get it here too, and so goes through the tests of this crate and of the daemons.
use crate::{
    Publication, Published, Snapshot,
    status::{
        audio::AudioState,
        brightness::BrightnessState,
        media::{
            MediaContentType, MediaContentTypeSource, MediaControlMode, MediaPlayer, MediaSource,
            MediaSourceService, MediaState,
        },
        osd_hardware::OsdHardwareState,
        theme::ThemeRoles,
    },
};

/// Text that a writer of lines or of markup could spoil.
pub const ERROR: &str = "Example \"é\" 🦀\n\t\\ \u{1} </x>";
/// 2025-12-22.
pub const NOW_MS: i64 = 1_766_400_000_000;

fn error() -> Option<String> {
    Some(ERROR.into())
}

pub fn audio() -> AudioState {
    AudioState {
        available: true,
        sink_name: "alsa_output.example".into(),
        sink_description: "Speakers".into(),
        volume_percent: 55,
        muted: true,
        input_available: true,
        source_name: "alsa_input.example".into(),
        source_description: "Microphone".into(),
        input_muted: true,
        error: error(),
    }
}

pub fn brightness() -> BrightnessState {
    BrightnessState {
        available: true,
        device: "example_backlight".into(),
        brightness: 9_007_199_254_740_991,
        max_brightness: 9_007_199_254_740_993,
        percent: 62,
        error: error(),
    }
}

pub fn media() -> MediaState {
    let player = MediaPlayer {
        id: "org.mpris.MediaPlayer2.example".into(),
        // Never sent: a name of a connection on the bus.
        owner: String::new(),
        metadata_sources: [("title".into(), "web".into())].into(),
        identity: "Example player".into(),
        desktop_entry: "com.example.Player".into(),
        content_type: MediaContentType::Podcast,
        content_type_source: MediaContentTypeSource::Url,
        source: Some(MediaSource {
            url: "https://media.example/episode".into(),
            service: Some(MediaSourceService::Pocketcasts),
        }),
        control_mode: MediaControlMode::Seek,
        playback_status: "Playing".into(),
        title: "Episode 1".into(),
        artist: "Example".into(),
        album: "Season 2".into(),
        art_url: "https://media.example/art.png".into(),
        length_us: 1_800_000_001,
        position_us: 60_000_002,
        position_observed_at_unix_ms: 1_766_400_000_003,
        playback_rate: 1.25,
        can_raise: true,
        can_control: true,
        can_play: true,
        can_pause: true,
        can_seek: true,
        can_next: true,
        can_previous: true,
    };
    MediaState {
        available: true,
        active_player: Some(player.id.clone()),
        pinned_player: Some(player.id.clone()),
        players: vec![player],
        error: error(),
    }
}

pub fn osd_hardware() -> OsdHardwareState {
    OsdHardwareState {
        available: true,
        caps_lock: true,
        num_lock: true,
        keyboard_backlight_percent: Some(33),
        microphone_privacy: true,
        camera_privacy: true,
        error: error(),
    }
}

/// The state of every stream that has a type.
pub fn snapshot() -> Snapshot {
    fn published<T>(revision: u64, state: T) -> Option<Published<T>> {
        let publication = Publication {
            epoch: "example-epoch".into(),
            revision,
            previous_epoch: Some("example-epoch-before".into()),
        };
        Some(Published { publication, state })
    }
    Snapshot {
        audio: published(2, audio()),
        brightness: published(4, brightness()),
        media: published(6, media()),
        osd_hardware: published(9, osd_hardware()),
        theme: published(13, ThemeRoles::default()),
        others: Default::default(),
    }
}

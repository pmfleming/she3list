//! Made-up values with every optional part present and hardly two numbers alike.
//!
//! Every field is written out, without `..Default::default()`: a state that gets a field has to
//! get it here too, and so goes through the tests of this crate and of the daemon.
use super::{
    OsdHardwareState, StatusSnapshot,
    audio::AudioState,
    brightness::BrightnessState,
    media::{
        LookedUp, MediaContentType, MediaContentTypeSource, MediaControlMode, MediaPlayer,
        MediaSource, MediaSourceService, MediaState, PlaybackStatus,
    },
    theme::ThemeRoles,
};
use crate::published::Published;

fn error() -> Option<String> {
    Some("Example \"é\" 🦀\n\t\\ \u{1} </x>".into())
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
        brightness: u64::MAX - 1,
        max_brightness: u64::MAX,
        percent: 62,
        error: error(),
    }
}

pub fn media() -> MediaState {
    let player = MediaPlayer {
        id: "org.mpris.MediaPlayer2.example".into(),
        identity: "Example player".into(),
        desktop_entry: "com.example.Player".into(),
        content_type: MediaContentType::Podcast,
        content_type_source: MediaContentTypeSource::Url,
        source: Some(MediaSource {
            url: "https://media.example/episode".into(),
            service: Some(MediaSourceService::Pocketcasts),
        }),
        control_mode: MediaControlMode::Seek,
        playback_status: PlaybackStatus::Playing,
        title: "Episode 1".into(),
        artist: "Example".into(),
        album: "Season 2".into(),
        art_url: "https://media.example/art.png".into(),
        looked_up: vec![LookedUp::Title, LookedUp::Artwork],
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

pub fn snapshot() -> StatusSnapshot {
    StatusSnapshot {
        media: Published::example(media()),
        audio: Published::example(audio()),
        brightness: Published::example(brightness()),
        osd_hardware: Published::example(osd_hardware()),
        theme: Published::example(ThemeRoles::default()),
    }
}

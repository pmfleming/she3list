//! Made-up values with every optional part present and hardly two numbers alike.
//!
//! Every field is written out, without `..Default::default()`: a state that gets a field
//! has to get it here too, and so goes through the tests of this crate and of the daemons.
use serde_json::json;

use crate::{
    Publication, Published, Snapshot,
    displays::{
        DisplayPolicy, DisplayPolicyState, DockingState, focus,
        layout::{Advanced, Alignment, Document, Identity, Layout, Relative, Setting, Side, Trial},
        output::{Hardware, Mode, Observed, Options, Output},
        profiles,
    },
    notifications::{
        active::{
            ActiveNotification, ContextAction, NotificationAction, NotificationActiveState,
            NotificationHints, ToastDeck,
        },
        center::{
            AppSummary, CenterPage, DateBucket, Preview, PreviewHints, Timeline, TimelineEntry,
        },
        history::{CatalogRecord, HistoryNotification, HistoryPage, Position},
        settings::{AppPolicy, NotificationState, Settings, Sharing},
    },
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

pub fn notification() -> ActiveNotification {
    ActiveNotification {
        id: 42,
        identity_icon: "/icons/example.svg".into(),
        context_actions: vec![ContextAction {
            key: "copy-code".into(),
            label: "Copy 123456".into(),
            icon: "content_copy".into(),
        }],
        interaction_blocked: true,
        app_name: "Example Chat".into(),
        app_icon: "example-chat".into(),
        summary: "Alex".into(),
        body: "Your code is 123456".into(),
        actions: vec![NotificationAction {
            key: "default".into(),
            label: "Open".into(),
        }],
        hints: NotificationHints {
            urgency: 2,
            category: "im.received".into(),
            desktop_entry: "com.example.Chat".into(),
            image_path: "/images/alex.png".into(),
            sound_name: "message-new-instant".into(),
            sound_file: "/sounds/message.oga".into(),
            resident: true,
            transient: true,
            suppress_sound: true,
            image_data_present: true,
        },
        created_unix_ms: 1_766_399_000_001,
        updated_unix_ms: 1_766_399_000_002,
        expires_unix_ms: Some(1_766_399_000_003),
        toast_visible: true,
        dnd_bypass: true,
        toast_expires_unix_ms: Some(1_766_399_000_004),
        group_key: "com.example.Chat:alex".into(),
        source_monitor: "DP-1".into(),
        snoozed_until_unix_ms: Some(1_766_399_000_005),
    }
}

pub fn notification_active() -> NotificationActiveState {
    NotificationActiveState {
        available: true,
        revision: 17,
        notifications: vec![notification()],
        toast_decks: vec![ToastDeck {
            monitor: "DP-1".into(),
            key: "com.example.Chat:alex".into(),
            records: vec![notification()],
        }],
        error: error(),
    }
}

pub fn notifications() -> NotificationState {
    NotificationState {
        available: true,
        count: 4,
        dnd: true,
        dnd_until_unix_ms: Some(1_766_410_000_000),
        inhibited: true,
        text: "4".into(),
        tooltip: "4 notifications".into(),
        alt: "dnd-notification".into(),
        class_name: "dnd-notification".into(),
        backend: "native".into(),
        history_revision: 18,
        settings: Some(Settings {
            countdown: true,
            code_expiry_seconds: 120,
            history_days: 30,
        }),
        sharing: Some(Sharing {
            available: true,
            active: true,
            prompt: true,
            generation: 3,
            until_unix_ms: Some(1_766_405_000_000),
            until_sharing_ends: true,
        }),
        app_policies: [(
            "com.example.Chat".into(),
            AppPolicy {
                silent: true,
                until_unix_ms: Some(1_766_406_000_000),
                group_similar: true,
                bypass_dnd: true,
            },
        )]
        .into(),
        error: error(),
    }
}

fn setting() -> Setting {
    Setting {
        name: "DP-1".into(),
        mode: "3840x2160@120.00Hz".into(),
        x: 1536,
        y: -40,
        scale: 1.5,
        transform: 1,
        enabled: true,
        mirror_of: "HDMI-A-1".into(),
        identity: Some(Identity {
            make: "Example".into(),
            model: "Desk 27".into(),
            serial: "DESK-1".into(),
            description: "Example Desk 27".into(),
        }),
        relative: Some(Relative {
            reference: "eDP-1".into(),
            side: Side::Right,
            alignment: Alignment::Center,
            gap: 8,
        }),
        match_connector: true,
        advanced: advanced(),
    }
}

fn advanced() -> Advanced {
    Advanced {
        vrr: Some(true),
        bit_depth: Some(10),
        color: Some("hdr".into()),
        sdr_brightness: Some(1.2),
        sdr_saturation: Some(0.9),
    }
}

fn layout() -> Layout {
    Layout {
        outputs: vec![setting()],
    }
}

pub fn display_policy() -> DisplayPolicyState {
    DisplayPolicyState {
        available: true,
        baseline: "baseline-desk".into(),
        policy: DisplayPolicy {
            prefer_external: true,
        },
        status: "layout-preview".into(),
        docking_state: DockingState::Failed,
        error: error(),
        outputs: vec![Output {
            observed: Observed {
                id: 1,
                name: "DP-1".into(),
                description: "Example Desk 27".into(),
                make: "Example".into(),
                model: "Desk 27".into(),
                serial: "DESK-1".into(),
                width: 3840,
                height: 2160,
                disabled: true,
                focused: true,
                scale: 1.5,
                refresh_rate: 119.88,
                x: 1537,
                y: -41,
                transform: 3,
                available_modes: vec!["3840x2160@119.88Hz".into()],
                mirror_of: "2".into(),
                vrr: Some(true),
                current_format: Some("XRGB2101010".into()),
                color_management_preset: Some("hdr".into()),
                sdr_brightness: Some(1.1),
                sdr_saturation: Some(0.8),
                hardware_details: Hardware {
                    hdr: Some(true),
                    bt2020: Some(false),
                    chroma: Some(true),
                    vrr_capable: Some(true),
                },
            },
            supported: true,
            internal: true,
            current_mode: "3840x2160@119.88Hz".into(),
            modes: vec![Mode {
                id: "3840x2160@119.88Hz".into(),
                width: 3840,
                height: 2160,
                rate: 119.88,
                size: "3840 × 2160".into(),
            }],
            mirror_of: "HDMI-A-1".into(),
            advanced_observed: advanced(),
            advanced_options: Options {
                vrr: vec![false, true],
                bit_depth: vec![8, 10],
                color: vec!["srgb".into(), "hdr".into()],
                sdr_brightness: true,
                sdr_saturation: true,
            },
        }],
        layout: Document {
            profiles: profiles::Catalog {
                items: vec![profiles::Profile {
                    name: "Desk".into(),
                    layout: layout(),
                    required: vec!["DP-1".into()],
                    priority: -10,
                    plugged: Some(true),
                    lid_closed: Some(false),
                }],
                automatic: true,
                active: Some("Desk".into()),
                fallback: Some("Travel".into()),
                revision: 4,
                attempted: Some("Office".into()),
                error: error(),
            },
            manual_enablement: true,
            saved: layout(),
            trial: Some(Trial {
                profile: Some("Desk".into()),
                automatic: true,
                id: "trial-desk".into(),
                expires_at: 2_147_483_647,
                proposed: layout(),
                previous: layout(),
            }),
        },
        focus: focus::State {
            available: true,
            values: [
                ("cursor:no_warps".into(), json!(true)),
                ("input:follow_mouse".into(), json!(2)),
            ]
            .into(),
            saved: [("cursor:no_warps".into(), json!(false))].into(),
            error: error(),
        },
        configured_outputs: vec![setting()],
        profile_context: profiles::Context {
            plugged: Some(true),
            lid_closed: Some(false),
        },
        profile_reason: "Matched: Desk (priority -10, 1 required displays)".into(),
        profile_bindings: [("DP-1".into(), "DP-2".into())].into(),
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
        display_policy: published(5, display_policy()),
        media: published(6, media()),
        notification_active: published(7, notification_active()),
        notifications: published(8, notifications()),
        osd_hardware: published(9, osd_hardware()),
        theme: published(13, ThemeRoles::default()),
        others: Default::default(),
    }
}

pub fn position() -> Position {
    Position {
        created: 1_766_399_000_001,
        id: 42,
    }
}

pub fn notification_entry() -> HistoryNotification {
    HistoryNotification {
        history_id: 77,
        notification: notification(),
        closed_unix_ms: Some(1_766_399_500_000),
        close_reason: Some(2),
    }
}

fn catalog_record() -> CatalogRecord {
    CatalogRecord {
        history_id: Some(77),
        notification: notification(),
        closed_unix_ms: Some(1_766_399_500_000),
        close_reason: Some(2),
    }
}

pub fn history_page() -> HistoryPage {
    HistoryPage {
        epoch: "example-epoch".into(),
        revision: "18".into(),
        query: "code".into(),
        records: vec![catalog_record()],
        next_cursor: Some("cursor".into()),
        scope_limit: 5_000,
        anchor_reached: true,
    }
}

fn preview() -> Preview {
    Preview {
        id: 42,
        created_unix_ms: 1_766_399_000_001,
        app_key: "com.example.Chat".into(),
        app_name: "Example Chat".into(),
        app_icon: "example-chat".into(),
        identity_icon: "/icons/example.svg".into(),
        hints: PreviewHints {
            desktop_entry: "com.example.Chat".into(),
            image_path: "/images/alex.png".into(),
        },
        summary: "Alex".into(),
        body: "Your code is 123456".into(),
        closed_unix_ms: Some(1_766_399_500_000),
        snoozed_until_unix_ms: Some(1_766_399_000_005),
    }
}

/// One of each view.
pub fn center_pages() -> [CenterPage; 3] {
    let (epoch, revision, query) = ("example-epoch", "18", "code");
    [
        CenterPage::Timeline(Timeline {
            epoch: epoch.into(),
            revision: revision.into(),
            query: query.into(),
            app_key: "com.example.Chat".into(),
            dates: vec![DateBucket {
                key: "2025-12-22".into(),
                count: 3,
            }],
            period_day: "2025-12-22".into(),
            recent: Some(vec![preview()]),
            date: "2025-12-22".into(),
            count: 3,
            total_rows: 4,
            offset: 5,
            next_offset: Some(6),
            anchor_reached: true,
            entries: vec![TimelineEntry {
                key: "example".into(),
                preview: preview(),
                members: vec![position()],
            }],
        }),
        CenterPage::Apps {
            epoch: epoch.into(),
            revision: revision.into(),
            query: query.into(),
            apps: vec![AppSummary {
                key: "com.example.Chat".into(),
                count: 3,
                total_count: 7,
                latest: preview(),
            }],
            total_apps: 8,
            offset: 9,
            next_offset: Some(10),
            anchor_reached: true,
        },
        CenterPage::App {
            epoch: epoch.into(),
            revision: revision.into(),
            query: query.into(),
            app_key: "com.example.Chat".into(),
            count: 11,
            total_count: 12,
            page: 2,
            pages: 3,
            overview: vec![preview()],
            entries: vec![preview()],
            selected: Some(Box::new(catalog_record())),
        },
    ]
}

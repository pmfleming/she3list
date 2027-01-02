//! Made-up values with everything optional in them, for the tables and the tests of both sides.
use super::{
    NotificationSnapshot,
    active::{
        ActiveNotification, ContextAction, Incoming, NotificationAction, NotificationActiveState,
        NotificationHints, ToastDeck,
    },
    center::{
        AppPage, AppSummary, AppsPage, CenterPage, DateBucket, Preview, PreviewHints, Timeline,
        TimelineEntry,
    },
    history::{
        CatalogRecord, Cursor, DeleteConfirmation, HistoryNotification, HistoryPage, Position,
    },
    settings::{AppPolicy, NotificationState, Settings, Sharing},
};
use crate::published::Published;

fn error() -> Option<String> {
    Some("An example, \"quoted\"\nand in two lines".into())
}

pub fn snapshot() -> NotificationSnapshot {
    NotificationSnapshot {
        notifications: Published::example(notifications()),
        active: Published::example(active()),
    }
}

pub fn hints() -> NotificationHints {
    NotificationHints {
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
    }
}

pub fn incoming() -> Incoming {
    Incoming {
        app_name: "Example Chat".into(),
        app_icon: "example-chat".into(),
        summary: "Alex".into(),
        body: "Your code is 123456".into(),
        actions: vec![NotificationAction {
            key: "default".into(),
            label: "Open".into(),
        }],
        hints: hints(),
        expire_timeout: -1,
    }
}

pub fn notification() -> ActiveNotification {
    let incoming = incoming();
    ActiveNotification {
        id: 42,
        identity_icon: "/icons/example.svg".into(),
        context_actions: vec![ContextAction {
            key: "copy-code".into(),
            label: "Copy 123456".into(),
            icon: "content_copy".into(),
        }],
        interaction_blocked: true,
        app_name: incoming.app_name,
        app_icon: incoming.app_icon,
        summary: incoming.summary,
        body: incoming.body,
        actions: incoming.actions,
        hints: incoming.hints,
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

pub fn active() -> NotificationActiveState {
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
            "desktop:com.example.Chat".into(),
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

pub fn position() -> Position {
    Position {
        created: 1_766_399_000_001,
        id: 42,
    }
}

pub fn entry() -> HistoryNotification {
    HistoryNotification {
        history_id: 77,
        notification: notification(),
        closed_unix_ms: Some(1_766_399_500_000),
        close_reason: Some(2),
    }
}

pub fn record() -> CatalogRecord {
    let entry = entry();
    CatalogRecord {
        history_id: Some(entry.history_id),
        notification: entry.notification,
        closed_unix_ms: entry.closed_unix_ms,
        close_reason: entry.close_reason,
    }
}

const EPOCH: &str = "example-epoch";
const APP: &str = "desktop:com.example.Chat";

pub fn history_page() -> HistoryPage {
    HistoryPage {
        epoch: EPOCH.into(),
        revision: 18,
        query: "code".into(),
        records: vec![record()],
        next_cursor: Some(Cursor {
            epoch: EPOCH.into(),
            revision: 18,
            query: "code".into(),
            before: position(),
            expires_unix_ms: 1_766_400_120_000,
        }),
        scope_limit: 5_000,
        anchor_reached: true,
    }
}

pub fn confirmation() -> DeleteConfirmation {
    DeleteConfirmation {
        token: "confirmation-token".into(),
        count: 3,
        app_key: Some(APP.into()),
        selected: Some(position()),
        expires_unix_ms: 1_766_400_060_000,
    }
}

fn preview() -> Preview {
    Preview {
        id: 42,
        created_unix_ms: 1_766_399_000_001,
        app_key: APP.into(),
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

pub fn apps_page() -> AppsPage {
    AppsPage {
        epoch: EPOCH.into(),
        revision: 18,
        query: "code".into(),
        apps: vec![AppSummary {
            key: APP.into(),
            count: 3,
            total_count: 7,
            latest: preview(),
        }],
        total_apps: 8,
        offset: 9,
        next_offset: Some(10),
        anchor_reached: true,
    }
}

pub fn app_page() -> AppPage {
    AppPage {
        epoch: EPOCH.into(),
        revision: 18,
        query: "code".into(),
        app_key: APP.into(),
        count: 11,
        total_count: 12,
        page: 2,
        pages: 3,
        overview: vec![preview()],
        entries: vec![preview()],
        selected: Some(record()),
    }
}

pub fn timeline() -> Timeline {
    Timeline {
        epoch: EPOCH.into(),
        revision: 18,
        query: "code".into(),
        app_key: APP.into(),
        dates: vec![DateBucket {
            key: "2025-12-22".into(),
            count: 3,
        }],
        period_day: Some("2025-12-22".into()),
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
    }
}

/// One of each view.
pub fn center_pages() -> [CenterPage; 3] {
    [
        CenterPage::Apps(apps_page()),
        CenterPage::App(Box::new(app_page())),
        CenterPage::Timeline(timeline()),
    ]
}

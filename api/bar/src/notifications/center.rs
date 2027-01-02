//! What the notification center shows: the apps, one app, or one app by date.
use serde::{Deserialize, Serialize};

use super::{
    READ, examples,
    history::{CatalogRecord, NotRead, Position},
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum View {
    /// A page of apps, each with its newest notification.
    Apps,
    /// One app, five notifications to a page.
    App,
    /// One app, the notifications of a day or period.
    Timeline,
}

/// Pages that go together have the same `epoch` and `revision`. From the second one on the
/// question has those of the first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CenterQuery {
    pub view: View,
    /// At most 1024 bytes.
    pub query: String,
    pub offset: u32,
    pub epoch: Option<String>,
    pub revision: Option<u64>,
    pub app_anchor: Option<String>,
    pub app_key: Option<String>,
    /// From 1.
    pub page: u32,
    pub page_anchor: Option<Position>,
    pub selected: Option<Position>,
    pub group_key: Option<String>,
    /// `YYYY-MM-DD`, or with `period_groups` one of `today`, `week`, `month` and `older`.
    pub date: Option<String>,
    pub period_groups: bool,
    /// [`Timeline::period_day`] of the first page.
    pub period_day: Option<String>,
    pub timeline_anchor: Option<String>,
    pub group_similar: bool,
}

impl CenterQuery {
    /// The first page of a view, of everything.
    pub fn new(view: View) -> Self {
        Self {
            view,
            query: String::new(),
            offset: 0,
            epoch: None,
            revision: None,
            app_anchor: None,
            app_key: None,
            page: 1,
            page_anchor: None,
            selected: None,
            group_key: None,
            date: None,
            period_groups: false,
            period_day: None,
            timeline_anchor: None,
            group_similar: true,
        }
    }
}

/// The view that was asked for.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum CenterPage {
    Apps(AppsPage),
    App(Box<AppPage>),
    Timeline(Timeline),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppsPage {
    pub epoch: String,
    pub revision: u64,
    pub query: String,
    pub apps: Vec<AppSummary>,
    pub total_apps: u32,
    pub offset: u32,
    pub next_offset: Option<u32>,
    pub anchor_reached: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppPage {
    pub epoch: String,
    pub revision: u64,
    pub query: String,
    pub app_key: String,
    pub count: u32,
    pub total_count: u32,
    pub page: u32,
    pub pages: u32,
    pub overview: Vec<Preview>,
    pub entries: Vec<Preview>,
    pub selected: Option<CatalogRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSummary {
    pub key: String,
    pub count: u32,
    pub total_count: u32,
    pub latest: Preview,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preview {
    pub id: u32,
    pub created_unix_ms: u64,
    pub app_key: String,
    pub app_name: String,
    pub app_icon: String,
    pub identity_icon: String,
    pub hints: PreviewHints,
    pub summary: String,
    pub body: String,
    pub closed_unix_ms: Option<u64>,
    pub snoozed_until_unix_ms: Option<u64>,
}

/// Only what a small card needs for its picture.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PreviewHints {
    pub desktop_entry: String,
    pub image_path: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    pub epoch: String,
    pub revision: u64,
    pub query: String,
    pub app_key: String,
    pub dates: Vec<DateBucket>,
    /// The day from which the periods are counted, `None` without them.
    pub period_day: Option<String>,
    /// The newest three, `None` without periods.
    pub recent: Option<Vec<Preview>>,
    pub date: String,
    pub count: u32,
    pub total_rows: u32,
    pub offset: u32,
    pub next_offset: Option<u32>,
    pub anchor_reached: bool,
    pub entries: Vec<TimelineEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DateBucket {
    pub key: String,
    pub count: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub key: String,
    pub preview: Preview,
    pub members: Vec<Position>,
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::NotificationDaemon];
    table: 13;
    methods {
        QueryCenter {
            name: "notifications.queryCenter", params: CenterQuery, result: CenterPage,
            refuses: NotRead, handler: query_center, policy: READ,
            example: CenterQuery::new(View::Apps),
            result_example: CenterPage::Apps(examples::apps_page()),
        }
    }
}

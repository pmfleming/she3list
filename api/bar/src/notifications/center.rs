//! What the notification center shows: the apps, one app, or one app by date.
use serde::{Deserialize, Serialize};

use super::history::{CatalogRecord, Position};

/// The values of [`CenterQuery::view`].
pub mod view {
    /// A page of apps, each with its newest notification.
    pub const APPS: &str = "apps";
    /// One app, five notifications to a page.
    pub const APP: &str = "app";
    /// One app, the notifications of a day or period.
    pub const TIMELINE: &str = "timeline";
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CenterQuery {
    pub view: String,
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub offset: usize,
    pub epoch: Option<String>,
    pub revision: Option<String>,
    pub app_anchor: Option<String>,
    pub app_key: Option<String>,
    #[serde(default = "first_page")]
    pub page: usize,
    pub page_anchor: Option<Position>,
    pub selected: Option<Position>,
    pub group_key: Option<String>,
    pub date: Option<String>,
    #[serde(default)]
    pub period_groups: bool,
    pub period_day: Option<String>,
    pub timeline_anchor: Option<String>,
    #[serde(default = "default_grouping")]
    pub group_similar: bool,
}

impl CenterQuery {
    /// The first page of a view, of everything.
    pub fn new(view: impl Into<String>) -> Self {
        Self {
            view: view.into(),
            query: String::new(),
            offset: 0,
            epoch: None,
            revision: None,
            app_anchor: None,
            app_key: None,
            page: first_page(),
            page_anchor: None,
            selected: None,
            group_key: None,
            date: None,
            period_groups: false,
            period_day: None,
            timeline_anchor: None,
            group_similar: default_grouping(),
        }
    }
}

const fn first_page() -> usize {
    1
}

const fn default_grouping() -> bool {
    true
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "view")]
pub enum CenterPage {
    #[serde(rename = "timeline")]
    Timeline(Timeline),
    #[serde(rename = "apps")]
    Apps {
        epoch: String,
        revision: String,
        query: String,
        apps: Vec<AppSummary>,
        total_apps: usize,
        offset: usize,
        next_offset: Option<usize>,
        anchor_reached: bool,
    },
    #[serde(rename = "app")]
    App {
        epoch: String,
        revision: String,
        query: String,
        app_key: String,
        count: usize,
        total_count: usize,
        page: usize,
        pages: usize,
        overview: Vec<Preview>,
        entries: Vec<Preview>,
        selected: Option<Box<CatalogRecord>>,
    },
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AppSummary {
    pub key: String,
    pub count: usize,
    pub total_count: usize,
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
    pub revision: String,
    pub query: String,
    pub app_key: String,
    pub dates: Vec<DateBucket>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub period_day: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub recent: Option<Vec<Preview>>,
    pub date: String,
    pub count: usize,
    pub total_rows: usize,
    pub offset: usize,
    pub next_offset: Option<usize>,
    pub anchor_reached: bool,
    pub entries: Vec<TimelineEntry>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DateBucket {
    pub key: String,
    pub count: usize,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TimelineEntry {
    pub key: String,
    pub preview: Preview,
    pub members: Vec<Position>,
}

//! The items of the agenda, which are events and tasks.
//!
//! [`Record`] and what it is made of refuse fields that they do not know: the daemon
//! stores them. So they get no new field without a new version of the protocol.
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CatalogInfo {
    pub catalog_revision: u64,
    pub import_revision: u64,
    pub today: String,
    pub timezone: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ItemKind {
    Event,
    Task,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ScheduleMode {
    #[default]
    Date,
    Timed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Schedule {
    pub mode: ScheduleMode,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub start_unix_ms: Option<i64>,
    pub end_unix_ms: Option<i64>,
    pub timezone: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capabilities {
    pub write: bool,
    pub delete: bool,
    pub complete: bool,
}

impl Capabilities {
    /// Of an item that belongs to the daemon and to nobody else.
    pub const fn local() -> Self {
        Self {
            write: true,
            delete: true,
            complete: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    pub id: String,
    pub label: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChecklistStep {
    pub id: String,
    pub text: String,
    pub checked: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct EventDetails {
    pub location: String,
    pub people: Vec<String>,
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct TaskDetails {
    pub priority: i64,
    pub status: String,
    pub completed: bool,
    pub completed_unix_ms: Option<i64>,
    pub checklist: Vec<ChecklistStep>,
}

/// An item as the daemon keeps it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub id: String,
    pub kind: ItemKind,
    pub source_id: String,
    pub source_uid: Option<String>,
    pub revision: u64,
    pub title: String,
    pub notes: String,
    pub links: Vec<Link>,
    pub schedule: Schedule,
    pub created_unix_ms: i64,
    pub modified_unix_ms: i64,
    pub capabilities: Capabilities,
    pub event: Option<EventDetails>,
    pub task: Option<TaskDetails>,
}

// Refusals name the types of the parameters, so they keep their names.

/// What a new item is made of. Without details it gets empty ones of its kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewItem {
    pub kind: ItemKind,
    pub title: String,
    #[serde(default)]
    pub notes: String,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default)]
    pub schedule: Schedule,
    #[serde(default)]
    pub event: Option<EventDetails>,
    #[serde(default)]
    pub task: Option<TaskDetails>,
}

/// What of an item changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ItemPatch {
    pub title: Option<String>,
    pub notes: Option<String>,
    pub links: Option<Vec<Link>>,
    pub schedule: Option<Schedule>,
    pub event: Option<EventDetails>,
    pub task: Option<TaskDetails>,
}

/// Looks items up, the current ones first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ListRequest {
    pub query: String,
    /// `YYYY-MM-DD`.
    pub day: Option<String>,
    /// [`ListResult::next_cursor`], to go on after it.
    pub cursor: Option<String>,
    /// From 1 to 100, which is also what it is without one.
    pub limit: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Get {
    pub id: String,
}

/// Asks what became of a change, by the name that it had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Receipt {
    pub request_id: String,
}

/// Each change has a name that the caller makes up. The same name again changes nothing
/// and gives the first answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Create {
    pub request_id: String,
    pub item: NewItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Patch {
    pub request_id: String,
    pub id: String,
    pub expected_revision: u64,
    pub patch: ItemPatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Delete {
    pub request_id: String,
    pub id: String,
    pub expected_revision: u64,
}

/// Asks which days of a range have items.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MarkersRequest {
    pub from_date: String,
    pub to_date: String,
}

/// A time as somebody typed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub mode: ScheduleMode,
    pub start_text: String,
    pub end_text: String,
    pub timezone: String,
}

// The answers.

/// Which sources could not be read. Their items are those of the last time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDiagnostics {
    pub failing_source_count: usize,
    pub source_error: Option<String>,
}

/// An item without its longer texts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
    /// Always. Tells it from a [`Record`].
    pub summary: bool,
    pub id: String,
    pub kind: ItemKind,
    pub source_id: String,
    pub source_uid: Option<String>,
    pub revision: u64,
    pub title: String,
    pub schedule: Schedule,
    pub created_unix_ms: i64,
    pub modified_unix_ms: i64,
    pub capabilities: Capabilities,
    pub event: Option<EventSummary>,
    pub task: Option<TaskSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EventSummary {
    pub status: String,
    pub location: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskSummary {
    pub priority: i64,
    pub status: String,
    pub completed: bool,
    pub completed_unix_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListResult {
    #[serde(flatten)]
    pub diagnostics: SourceDiagnostics,
    pub items: Vec<Summary>,
    pub next_cursor: Option<String>,
    pub catalog_revision: u64,
    pub today: String,
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub item: Record,
    pub catalog_revision: u64,
}

/// What a change did.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationResult {
    pub item: Option<Record>,
    pub catalog_revision: u64,
    pub request_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub deleted_id: Option<String>,
}

/// What a day has.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    pub date: String,
    pub event: bool,
    pub task: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkersResult {
    #[serde(flatten)]
    pub diagnostics: SourceDiagnostics,
    pub days: Vec<Marker>,
    pub catalog_revision: u64,
    pub today: String,
    pub timezone: String,
}

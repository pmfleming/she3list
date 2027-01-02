//! The items of the agenda, which are events and tasks.
//!
//! [`Record`] and what it is made of are also what the store of the daemon keeps of an item,
//! and [`MutationResult`] what it keeps of a change. Their names and the attributes of `serde`
//! on them are those of the store, which is not read with a field that it does not know. The
//! names in [`NewItem`] and [`ItemPatch`] are in it too: the store knows a change that comes
//! twice by them.
use serde::{Deserialize, Serialize};

use super::{EFFECT, READ, examples};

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

/// What a new item is made of. Without details it gets empty ones of its kind.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewItem {
    pub kind: ItemKind,
    pub title: String,
    pub notes: String,
    pub links: Vec<Link>,
    pub schedule: Schedule,
    pub event: Option<EventDetails>,
    pub task: Option<TaskDetails>,
}

impl NewItem {
    /// One with a title and nothing else.
    pub fn new(kind: ItemKind, title: impl Into<String>) -> Self {
        Self {
            kind,
            title: title.into(),
            notes: String::new(),
            links: Vec::new(),
            schedule: Schedule::default(),
            event: None,
            task: None,
        }
    }
}

/// What of an item changes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ItemPatch {
    pub title: Option<String>,
    pub notes: Option<String>,
    pub links: Option<Vec<Link>>,
    pub schedule: Option<Schedule>,
    pub event: Option<EventDetails>,
    pub task: Option<TaskDetails>,
}

/// A place in a list, which only the daemon that made it can read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Cursor {
    /// Of which list, as it was then.
    pub list: [u8; 32],
    pub after: u32,
}

/// Looks items up, the current ones first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ListRequest {
    pub query: String,
    /// `YYYY-MM-DD`.
    pub day: Option<String>,
    /// [`ListResult::next_cursor`], to go on after it.
    pub cursor: Option<Cursor>,
    /// From 1 to 100, which is also what it is without one.
    pub limit: Option<u32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Get {
    pub id: String,
}

/// Asks what became of a change, by the name that it had.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Receipt {
    pub request_id: String,
}

/// Each change has a name that the caller makes up. The same name again changes nothing
/// and gives the first answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Create {
    pub request_id: String,
    pub item: NewItem,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Patch {
    pub request_id: String,
    pub id: String,
    pub expected_revision: u64,
    pub patch: ItemPatch,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Delete {
    pub request_id: String,
    pub id: String,
    pub expected_revision: u64,
}

/// Asks which days of a range have items, 370 days at most.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkersRequest {
    pub from_date: String,
    pub to_date: String,
}

/// A time as somebody typed it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypedSchedule {
    pub mode: ScheduleMode,
    pub start_text: String,
    pub end_text: String,
    pub timezone: String,
}

// The answers.

/// Which sources could not be read. Their items are those of the last time.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceDiagnostics {
    pub failing_source_count: u32,
    pub source_error: Option<String>,
}

/// An item without its longer texts.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Summary {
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
    pub diagnostics: SourceDiagnostics,
    pub items: Vec<Summary>,
    /// `None` at the end.
    pub next_cursor: Option<Cursor>,
    pub catalog_revision: u64,
    pub today: String,
    pub timezone: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub item: Record,
    pub catalog_revision: u64,
}

/// What a change did. The daemon keeps it, to give it again when the same change comes again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MutationResult {
    pub item: Option<Record>,
    pub catalog_revision: u64,
    pub request_id: String,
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
    pub diagnostics: SourceDiagnostics,
    pub days: Vec<Marker>,
    pub catalog_revision: u64,
    pub today: String,
    pub timezone: String,
}

/// Why nothing of the agenda was given.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotRead {
    /// There is no such item, or no more.
    NotFound,
    /// The items are others than when the cursor was made, or the day or the time zone is
    /// another. Begin again without a cursor.
    Changed,
    /// Nobody knows in which time zone the computer is, and so not which day it is.
    NoTimezone,
    /// The store is not open. [`ActivityState::error`](super::ActivityState::error) says why.
    Unavailable,
}

/// Why the agenda was not changed. Nothing happened. A refusal of a parameter names the part
/// of the item that is wrong, such as `title` or `links.url`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotChanged {
    /// There is no such item, or it comes from a calendar.
    NotFound,
    /// Somebody else changed it meanwhile: its revision is another one.
    Changed,
    /// The source of the item does not let it be changed like that.
    ReadOnly,
    /// It is an event, and this goes only with a task, or the other way round.
    OtherKind,
    /// Another change already had this name.
    NameUsed,
    /// The agenda has as many items as it can have, or as much in them.
    Full,
    /// The time is to be one of day and hour, and the time zone is not known.
    NoTimezone,
    /// The store is not open. [`ActivityState::error`](super::ActivityState::error) says why.
    Unavailable,
}

/// Why a time that somebody typed is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum NotATime {
    /// The clock does not show this time in that zone on that day, or not with this offset: it
    /// is where the clock is put forward or back.
    NotOnTheClock,
}

fn example_of(request_id: &str) -> Receipt {
    Receipt {
        request_id: request_id.into(),
    }
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::ActivityDaemon];
    table: 7;
    methods {
        List {
            name: "agenda.list", params: ListRequest, result: ListResult, refuses: NotRead,
            handler: list, policy: READ,
            example: ListRequest { limit: Some(100), ..Default::default() },
            result_example: examples::list(),
        }
        GetItem {
            name: "agenda.get", params: Get, result: Item, refuses: NotRead, handler: get_item,
            policy: READ, example: Get { id: "local-1".into() },
            result_example: Item { item: examples::record(), catalog_revision: 4 },
        }
        CreateItem {
            name: "agenda.create", params: Create, result: MutationResult, refuses: NotChanged,
            handler: create_item, policy: EFFECT,
            example: Create {
                request_id: "create-1".into(),
                item: NewItem::new(ItemKind::Event, "Plan release"),
            },
            result_example: examples::mutation(),
        }
        PatchItem {
            name: "agenda.patch", params: Patch, result: MutationResult, refuses: NotChanged,
            handler: patch_item, policy: EFFECT,
            example: Patch {
                request_id: "patch-1".into(),
                id: "local-1".into(),
                expected_revision: 1,
                patch: ItemPatch { title: Some("Release".into()), ..Default::default() },
            },
        }
        DeleteItem {
            name: "agenda.delete", params: Delete, result: MutationResult, refuses: NotChanged,
            handler: delete_item, policy: EFFECT,
            example: Delete {
                request_id: "delete-1".into(), id: "local-1".into(), expected_revision: 1,
            },
            result_example: MutationResult {
                item: None, deleted_id: Some("local-1".into()), ..examples::mutation()
            },
        }
        MarkDays {
            name: "agenda.markers", params: MarkersRequest, result: MarkersResult,
            refuses: NotRead, handler: mark_days, policy: READ,
            example: MarkersRequest {
                from_date: "2026-10-01".into(), to_date: "2026-10-31".into(),
            },
            result_example: examples::markers(),
        }
        /// `None` when there was no change of this name. Ask it when the answer to a change
        /// did not come: then nobody else knows whether it was made.
        ReadReceipt {
            name: "agenda.receipt", params: Receipt, result: Option<MutationResult>,
            refuses: NotRead, handler: read_receipt, policy: READ,
            example: example_of("create-1"), result_example: Some(examples::mutation()),
        }
        ReadSchedule {
            name: "agenda.schedule", params: TypedSchedule, result: Schedule, refuses: NotATime,
            handler: read_schedule, policy: READ,
            example: TypedSchedule {
                mode: ScheduleMode::Timed,
                start_text: "2026-10-27T10:00:00+01:00".into(),
                end_text: String::new(),
                timezone: "Europe/Berlin".into(),
            },
            result_example: examples::record().schedule,
        }
    }
}

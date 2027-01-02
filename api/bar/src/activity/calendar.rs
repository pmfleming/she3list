//! Events and to-dos, as a calendar shows them.
//!
//! The to-dos are the tasks of the [agenda](super::agenda) in a shorter form, and are kept
//! there.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    EFFECT, READ,
    agenda::{NotChanged, NotRead},
    examples,
};

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ActivityEvent {
    pub id: String,
    pub source_id: String,
    pub calendar_name: String,
    pub color: String,
    pub title: String,
    pub start_unix_ms: i64,
    pub end_unix_ms: i64,
    pub all_day: bool,
    pub start_date: Option<String>,
    pub end_date: Option<String>,
    pub timezone: Option<String>,
    pub location: String,
    pub url: String,
}

/// The daemon also reads these from `todos.json`, the file of an old version, which it takes
/// over once.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoItem {
    pub id: String,
    pub source_id: String,
    pub title: String,
    pub completed: bool,
    pub priority: u8,
    pub due_unix_ms: Option<i64>,
    pub due_date: Option<String>,
    pub created_unix_ms: i64,
    pub completed_unix_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityRange {
    pub from_unix_ms: i64,
    pub to_unix_ms: i64,
    pub events: Vec<ActivityEvent>,
    pub todos: Vec<TodoItem>,
    pub busy_dates: Vec<String>,
    /// By the date, `YYYY-MM-DD`.
    pub days: BTreeMap<String, ActivityDay>,
    /// How many items did not fit. They begin on the last day that has one here, or after it, and
    /// who asks from that day on gets them. Only [`busy_dates`](Self::busy_dates) has their days.
    pub left_out: u32,
    pub local_date: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ActivityDay {
    pub event_ids: Vec<String>,
    pub todo_ids: Vec<String>,
}

/// At most 370 days.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RangeRequest {
    pub from_unix_ms: i64,
    /// Not in it any more.
    pub to_unix_ms: i64,
}

/// It is due on a day, or at a time, or never.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreateTodoRequest {
    pub title: String,
    pub due_unix_ms: Option<i64>,
    pub due_date: Option<String>,
    /// From 0 to 9.
    pub priority: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompleteTodoRequest {
    pub id: String,
    pub completed: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TodoRequest {
    pub id: String,
}

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [super::ActivityDaemon];
    table: 6;
    methods {
        QueryRange {
            name: "activity.queryRange", params: RangeRequest, result: ActivityRange,
            refuses: NotRead, handler: query_range, policy: READ,
            example: RangeRequest {
                from_unix_ms: 1_767_225_600_000, to_unix_ms: 1_769_904_000_000,
            },
            result_example: examples::range(),
        }
        CreateTodo {
            name: "todos.create", params: CreateTodoRequest, result: TodoItem,
            refuses: NotChanged, handler: create_todo, policy: EFFECT,
            example: CreateTodoRequest {
                title: "Plan release".into(), due_unix_ms: None,
                due_date: Some("2026-01-20".into()), priority: 3,
            },
            result_example: examples::todo(),
        }
        CompleteTodo {
            name: "todos.complete", params: CompleteTodoRequest, result: TodoItem,
            refuses: NotChanged, handler: complete_todo, policy: EFFECT,
            example: CompleteTodoRequest { id: "local-1".into(), completed: true },
        }
        DeleteTodo {
            name: "todos.delete", params: TodoRequest, result: (), refuses: NotChanged,
            handler: delete_todo, policy: EFFECT, example: TodoRequest { id: "local-1".into() },
        }
    }
}

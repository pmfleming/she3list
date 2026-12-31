use super::{activity_wire, read_wire};
use crate::{
    activity::{contract_examples, model::ActivityState},
    state::StateStore,
};
use bar_api::{
    activity::{
        self,
        calendar::{CompleteTodoRequest, CreateTodoRequest, RangeRequest, TodoRequest},
    },
    replies::ErrorCode,
};
use serde_json::{Map, Value, json};

fn rejected(method: &str) -> Value {
    super::refuse(
        method,
        activity::Request::decode(method, Value::Null).unwrap_err(),
    )
}

fn success(reply: activity::Reply) -> Value {
    super::answer(Ok(reply))
}

fn failed(code: ErrorCode, message: &'static str) -> Value {
    super::answer(Err::<(), _>(activity_wire::failed(code)(anyhow::anyhow!(
        message
    ))))
}

pub(super) async fn fixture() -> Value {
    let range = contract_examples::range();
    let todo = range.todos[0].clone();
    let state = ActivityState {
        available: true,
        event_count: 1,
        incomplete_todo_count: 1,
        next_event: range.events.first().cloned(),
        ..Default::default()
    };
    let store = StateStore::default();
    store.update_activity(state.clone()).await;
    let snapshot = read_wire::snapshot(&store.snapshot().await);
    let mut cases = Map::new();
    let empty = contract_examples::empty_range();
    cases.insert("emptyRange".into(), json!({"method":"activity.queryRange", "params":RangeRequest { from_unix_ms:empty.from_unix_ms, to_unix_ms:empty.to_unix_ms }, "success":success(activity::QueryRange::reply(empty))}));
    cases.insert("range".into(), json!({"method":"activity.queryRange", "params":RangeRequest { from_unix_ms:range.from_unix_ms, to_unix_ms:range.to_unix_ms },
        "success":success(activity::QueryRange::reply(range)), "failed_params":{"from_unix_ms":0,"to_unix_ms":0},
        "failed":failed(ErrorCode::ActivityQueryFailed, "to_unix_ms must be greater than from_unix_ms"), "rejected":rejected("activity.queryRange")}));
    cases.insert("create".into(), json!({"method":"todos.create", "params":CreateTodoRequest {title:"  Plan review  ".into(), due_unix_ms:None, due_date:todo.due_date.clone(), priority:0},
        "success":success(activity::CreateTodo::reply(todo.clone())), "failed_params":{"title":"   "},
        "failed":failed(ErrorCode::TodoCreateFailed, "todo title cannot be empty"), "rejected":rejected("todos.create")}));
    for (key, completed) in [("complete", true), ("reopen", false)] {
        let mut changed = todo.clone();
        changed.completed = completed;
        changed.completed_unix_ms = completed.then_some(todo.created_unix_ms + 1000);
        cases.insert(key.into(), json!({"method":"todos.complete", "params":CompleteTodoRequest {id:todo.id.clone(), completed},
            "success":success(activity::CompleteTodo::reply(changed)), "failed_params":{"id":"missing"},
            "failed":failed(ErrorCode::TodoCompleteFailed, "todo missing was not found"), "rejected":rejected("todos.complete")}));
    }
    cases.insert("delete".into(), json!({"method":"todos.delete", "params":TodoRequest {id:todo.id.clone()},
        "success":success(activity::DeleteTodo::reply(todo.id)), "failed_params":{"id":"missing"},
        "failed":failed(ErrorCode::TodoDeleteFailed, "todo missing was not found"), "rejected":rejected("todos.delete")}));
    let mut refreshing = state.clone();
    refreshing.syncing = true;
    cases.insert("refresh".into(), json!({"method":"activity.refresh", "params":{}, "success":success(activity::Refresh::reply(activity_wire::refreshed(refreshing.clone())))}));
    let mut events = Map::new();
    for (key, state) in [("refreshing", refreshing), ("completed", state)] {
        let (_, mut receiver) = store.snapshot_and_subscribe().await;
        store.update_activity(state).await;
        events.insert(
            key.into(),
            read_wire::Event::changed("subscription-example", receiver.recv().await.unwrap())
                .into_value(),
        );
    }
    json!({"snapshot":snapshot, "cases":cases, "events":events})
}

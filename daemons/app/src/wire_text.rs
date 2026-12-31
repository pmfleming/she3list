//! The exact text of every kind of message, frozen in `test_support/wire-v2.txt`.
//!
//! The other contract tests compare JSON values, which says nothing about the order
//! of the keys or how a number is written. Each line of the file is a name, a tab and
//! the text as it is sent.
use crate::{
    api,
    daemon::events,
    protocol::{self, methods, replies::*, stream},
    service::StateRevision,
};
use examples::*;
use serde_json::Value;
use std::fmt::Write;

mod examples;

fn messages() -> Vec<(String, Value)> {
    let mut messages: Vec<(String, Value)> = Vec::new();
    // The sparse examples, with nulls, empty lists and every error code.
    for (kind, fixture) in [
        ("reply", protocol::reply_contract_fixture()),
        ("event", protocol::event_contract_fixture()),
    ] {
        for (name, message) in fixture.as_object().unwrap() {
            if name == "errors" {
                for (code, message) in message.as_object().unwrap() {
                    messages.push((format!("error {code}"), message.clone()));
                }
            } else {
                messages.push((format!("{kind} {name}"), message.clone()));
            }
        }
    }
    // The same kinds with every optional part present.
    for (name, reply) in [
        ("catalog", methods::Catalog::reply(snapshot())),
        ("query", methods::Query::reply(page())),
        ("history", methods::History::reply(history())),
        ("energy", methods::EnergyOverview::reply(energy())),
        ("execute", methods::Execute::reply(operation("running"))),
        (
            "status",
            methods::OperationStatus::reply(operation("completed")),
        ),
        ("settings", methods::UpdateSettings::reply(settings())),
    ] {
        messages.push((format!("full {name}"), api::success(reply)));
    }
    messages.push((
        "full operation".into(),
        events::operation("subscription-7", &operation("completed")).into_value(),
    ));
    messages.push((
        "full subscribed".into(),
        events::subscribed(
            stream::CATALOG,
            "subscription-7",
            StateRevision {
                catalog: 1,
                windows: 2,
                settings: 3,
                runtime: 4,
            },
        )
        .into_value(),
    ));
    messages.push((
        "quoting".into(),
        api::error(
            ErrorCode::OperationFailed,
            "\"é\" 🦀\n\t\\ \u{1} </x>".into(),
        ),
    ));
    messages
}

#[test]
fn every_message_keeps_its_exact_text() {
    let mut text = String::new();
    for (name, message) in messages() {
        writeln!(text, "{name}\t{message}").unwrap();
    }
    let frozen = include_str!("../test_support/wire-v2.txt");
    for (ours, frozen) in text.lines().zip(frozen.lines()) {
        assert_eq!(ours, frozen);
    }
    assert_eq!(text, frozen);
}

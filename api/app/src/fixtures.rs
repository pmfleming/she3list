//! The contract as files and as examples, made without a daemon.
//!
//! The examples go through the same constructors as what is sent. `debug` of
//! `app-daemon` prints them for callers that are not Rust, and tests of a caller can
//! show them.
use serde_json::{Map, Value};

use shelllist_daemon_core::persistence::{Persistence, PersistenceData};

use crate::{
    PERSISTENCE_HISTORY, STREAMS, VERSION,
    events::{Event, SubscribedData},
    examples,
    methods::{self, Method},
    model::{
        ApplicationEnergyOverview, ApplicationIdentity, ApplicationPage,
        ApplicationResourceHistory, ApplicationRuntime, ApplicationSummary, HistorySummary,
        OperationResult, ResourceUsage,
    },
    replies::{self, Cancelled, ErrorCode, Reply, RequestKind, Settings, Subscribed, Subscription},
    stream,
};

/// Every message of [`messages`] as it was sent before its type came to this crate: a
/// name, a tab and the text on each line. Frozen: a change here is a change of the wire.
pub const FROZEN_TEXT: &str = include_str!("../test_support/wire-v2.txt");

pub fn contract_fixture() -> serde_json::Result<Value> {
    let mut fixture =
        shelllist_daemon_core::load_fixture(include_str!("../test_support/app-api-v1.json"))?;
    fixture["version"] = serde_json::json!(VERSION);
    fixture["registry"] = crate::registry();
    Ok(fixture)
}

/// Canonical serialized resource shapes consumed by Shelllist presentation.
pub fn resource_contract_fixture() -> serde_json::Result<Value> {
    shelllist_daemon_core::load_fixture(include_str!("../test_support/app-resource-v1.json"))
}

/// Offline examples built with the same event constructors as live subscriptions.
pub fn event_contract_fixture() -> Value {
    let mut fixture = Map::new();
    let id = "subscription-example";
    for status in ["running", "completed", "failed", "cancelled"] {
        let operation = operation(status);
        fixture.insert(status.into(), Event::operation(id, &operation).into_value());
    }
    fixture.insert("gap".into(), Event::operation_gap(id, 4).into_value());
    for stream in STREAMS {
        // Exercise real 64-bit hashes through the wire constructors,
        // not tiny examples that hide JavaScript precision failures.
        let data = SubscribedData {
            catalog_revision: u64::MAX,
            window_revision: 1_u64 << 63,
            settings_revision: (1_u64 << 53) + 1,
            runtime_revision: u64::MAX - 7,
        };
        fixture.insert(
            format!("{stream}.subscribed"),
            Event::subscribed(stream, id, data).into_value(),
        );
    }
    for stream in [
        stream::APPLICATIONS,
        stream::WINDOWS,
        stream::CATALOG,
        stream::RESOURCES,
    ] {
        fixture.insert(
            stream.into(),
            Event::changed(stream, id, u64::MAX - 42).into_value(),
        );
    }
    let persistence = Persistence::example();
    let data = PersistenceData { persistence };
    fixture.insert(
        stream::PERSISTENCE.into(),
        Event::persistence(id, data).into_value(),
    );
    sorted(fixture)
}

fn sorted(fixture: Map<String, Value>) -> Value {
    let mut fixture = Value::Object(fixture);
    fixture.sort_all_objects();
    fixture
}

fn operation(status: &str) -> OperationResult {
    OperationResult {
        revision: match status {
            "accepted" => 1,
            "running" => 2,
            _ => 3,
        },
        id: "operation-example".into(),
        action: "activate".into(),
        target_id: "Alpha".into(),
        status: status.into(),
        message: format!("Application action {status}"),
        close: None,
        launch_backend: None,
        launch_scope: None,
        placement: None,
    }
}

fn page() -> ApplicationPage {
    ApplicationPage {
        revision: 41,
        generation: 7,
        has_more: false,
        hyprland_available: true,
        applications: vec![ApplicationSummary {
            software: None,
            identity: ApplicationIdentity {
                id: "Alpha".into(),
                kind: "desktop-application".into(),
                name: "Alpha".into(),
                generic_name: "Example application".into(),
                comment: String::new(),
                icon: String::new(),
                keywords: vec![],
                categories: vec![],
                category: "shell".into(),
                default_workspace_id: Some("1".into()),
                new_workspace: false,
                autostart: Some(false),
                startup_class: "Alpha".into(),
            },
            revision: 41,
            runtime: ApplicationRuntime {
                running: false,
                focused: false,
                running_count: 0,
                resources: ResourceUsage::default(),
                instances: vec![],
            },
            desktop_actions: vec![],
            match_score: 0,
            match_kind: "all".into(),
            runtime_score: 0,
            score: 0,
        }],
    }
}

/// Offline replies built with the same typed bodies and envelopes as live dispatch.
pub fn reply_contract_fixture() -> Value {
    let mut fixture = Map::new();
    for (method, reply) in [
        (
            Method::Catalog.name(),
            methods::Catalog::reply(crate::software::Snapshot {
                revision: 1,
                observed_at: 400,
                inventory_available: true,
                inventory_total: 0,
                inventory_included: 0,
                error: None,
                entries: vec![],
            }),
        ),
        (Method::Query.name(), methods::Query::reply(page())),
        (Method::Refresh.name(), methods::Refresh::reply(page())),
        (Method::Revision.name(), methods::Revision::reply(41)),
        (
            Method::History.name(),
            methods::History::reply(ApplicationResourceHistory {
                target_id: "Alpha".into(),
                summary: HistorySummary {
                    revision: "history-example".into(),
                    ..Default::default()
                },
                points: vec![],
                has_more: false,
                next_cursor: None,
            }),
        ),
        (
            Method::EnergyOverview.name(),
            methods::EnergyOverview::reply(ApplicationEnergyOverview::default()),
        ),
        (
            Method::UpdateSettings.name(),
            methods::UpdateSettings::reply(Settings {
                target_id: "Alpha".into(),
                category: "code".into(),
                workspace_id: Some("3".into()),
                new_workspace: false,
                autostart: Some(false),
            }),
        ),
        (
            Method::Execute.name(),
            methods::Execute::reply(operation("accepted")),
        ),
        (
            Method::OperationStatus.name(),
            methods::OperationStatus::reply(operation("completed")),
        ),
        (
            Method::Persistence.name(),
            methods::Persistence::reply(Persistence::ready(None)),
        ),
        (
            Method::ChoosePersistence.name(),
            methods::ChoosePersistence::reply(Persistence::ready(
                Persistence::example().last_recovery,
            )),
        ),
        (
            "subscribe",
            Reply::Subscribed(Subscribed {
                subscription: Subscription {
                    id: "subscription-example".into(),
                },
            }),
        ),
        (
            "cancel-subscription",
            Reply::Cancelled(Cancelled {
                cancelled: "subscription-example".into(),
                kind: RequestKind::Subscription,
            }),
        ),
        (
            "cancel-operation",
            Reply::Cancelled(Cancelled {
                cancelled: "operation-example".into(),
                kind: RequestKind::Operation,
            }),
        ),
    ] {
        fixture.insert(method.into(), replies::success(reply));
    }
    fixture.insert(
        "errors".into(),
        Value::Object(
            ErrorCode::ALL
                .iter()
                .map(|code| {
                    (
                        code.as_str().into(),
                        replies::error(*code, format!("Example {}", code.as_str())),
                    )
                })
                .collect(),
        ),
    );
    sorted(fixture)
}

/// Every kind of message, by name: the sparse examples above, and [`examples`], where
/// every optional part is present.
pub fn messages() -> Vec<(String, Value)> {
    let mut messages: Vec<(String, Value)> = Vec::new();
    for (kind, fixture) in [
        ("reply", reply_contract_fixture()),
        ("event", event_contract_fixture()),
    ] {
        for (name, message) in fixture.as_object().expect("an object of messages") {
            if name == "errors" {
                for (code, message) in message.as_object().expect("an object of errors") {
                    messages.push((format!("error {code}"), message.clone()));
                }
            } else {
                messages.push((format!("{kind} {name}"), message.clone()));
            }
        }
    }
    let operation = examples::operation("completed");
    let revisions = SubscribedData {
        catalog_revision: 1,
        window_revision: 2,
        settings_revision: 3,
        runtime_revision: 4,
    };
    let id = "subscription-7";
    let quoting = "\"é\" 🦀\n\t\\ \u{1} </x>";
    let full = [
        (
            "full catalog",
            methods::Catalog::reply(examples::snapshot()),
        ),
        ("full query", methods::Query::reply(examples::page())),
        ("full history", methods::History::reply(examples::history())),
        (
            "full energy",
            methods::EnergyOverview::reply(examples::energy()),
        ),
        (
            "full execute",
            methods::Execute::reply(examples::operation("running")),
        ),
        (
            "full status",
            methods::OperationStatus::reply(operation.clone()),
        ),
        (
            "full settings",
            methods::UpdateSettings::reply(examples::settings()),
        ),
        (
            "full persistence",
            methods::Persistence::reply(Persistence::example()),
        ),
        (
            "full persistence-part",
            methods::Persistence::reply(Persistence::example_with_part(PERSISTENCE_HISTORY)),
        ),
    ]
    .map(|(name, reply)| (name, replies::success(reply)));
    let rest = [
        (
            "full operation",
            Event::operation(id, &operation).into_value(),
        ),
        (
            "full subscribed",
            Event::subscribed(stream::CATALOG, id, revisions).into_value(),
        ),
        (
            "quoting",
            replies::error(ErrorCode::OperationFailed, quoting),
        ),
    ];
    messages.extend(
        full.into_iter()
            .chain(rest)
            .map(|(name, message)| (name.to_owned(), message)),
    );
    messages
}

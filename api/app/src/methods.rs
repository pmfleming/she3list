//! One declaration binds the types, names, schemas, policies and replies of a method.
//! The daemon implements [`Handler`]; a caller names the unit struct of the method.
use crate::{
    model::{
        ApplicationEnergyOverview, ApplicationPage, ApplicationResourceHistory, OperationResult,
    },
    params::{
        ApplicationAction, CatalogParams, EnergyOverviewParams, ExecuteParams,
        OperationStatusParams, QueryParams, ResourceHistoryParams, UpdateSettingsParams,
    },
    replies::{Reply, Settings},
    software::Snapshot,
    stream,
};
use serde_json::{Value, json};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    persistence::{self, Choose},
};

const READ: MethodPolicy = MethodPolicy::new(
    ExecutionMode::Read,
    Sensitivity::SensitiveRead,
    "applications",
);
const EFFECT: MethodPolicy =
    MethodPolicy::new(ExecutionMode::Effect, Sensitivity::Effect, "applications");
const OPERATION: MethodPolicy = MethodPolicy {
    ack_budget_ms: 1000,
    ..MethodPolicy::new(
        ExecutionMode::Operation,
        Sensitivity::Effect,
        "applications",
    )
};

shelllist_daemon_core::declare_api! {
    daemons: [crate::AppDaemon];
    reply: Reply;
    Catalog {
        name: "applications.catalog", params: CatalogParams, result: Snapshot, handler: catalog,
        reply: |catalog| Reply::Catalog { catalog }, response_key: "catalog",
        policy: READ, stream: stream::CATALOG, example: CatalogParams::default(),
    }
    Query {
        name: "applications.query", params: QueryParams, result: ApplicationPage, handler: query,
        reply: |applications| Reply::Applications { applications }, response_key: "applications",
        policy: READ, stream: stream::APPLICATIONS,
        example: QueryParams { query: String::new(), category: String::new(), generation: 1, limit: 500 },
    }
    Revision {
        name: "applications.revision", params: Value, result: u64, handler: revision,
        reply: |revision| Reply::Revision { revision }, response_key: "revision",
        policy: READ, stream: stream::APPLICATIONS, example: json!({}),
    }
    History {
        name: "applications.history", params: ResourceHistoryParams, result: ApplicationResourceHistory, handler: history,
        reply: |history| Reply::History { history }, response_key: "history",
        policy: READ, stream: stream::APPLICATIONS,
        example: ResourceHistoryParams { target_id: "org.example.App.desktop".into(), since_ms: Some(0), until_ms: Some(15000), cursor: None, limit: 1000 },
        pagination: json!({"kind":"opaque-cursor", "request_field":"cursor", "response_field":"next_cursor", "order":"oldest-first", "summary_field":"summary", "summary_scope":"full-selected-window", "summary_weighting":"observed-duration", "summary_revision_field":"revision"}),
    }
    EnergyOverview {
        name: "applications.energyOverview", params: EnergyOverviewParams, result: ApplicationEnergyOverview, handler: energy_overview,
        reply: |energy_overview| Reply::EnergyOverview { energy_overview }, response_key: "energy_overview",
        policy: READ, stream: stream::APPLICATIONS, example: EnergyOverviewParams { since_ms: 0, limit: 20 },
    }
    Refresh {
        name: "applications.refresh", params: QueryParams, result: ApplicationPage, handler: refresh,
        reply: |applications| Reply::Applications { applications }, response_key: "applications",
        policy: EFFECT, stream: stream::APPLICATIONS,
        example: QueryParams { query: String::new(), category: String::new(), generation: 1, limit: 500 },
    }
    Execute {
        name: "applications.execute", params: ExecuteParams, result: OperationResult, handler: execute,
        reply: |operation| Reply::Operation { operation }, response_key: "operation",
        policy: OPERATION, stream: stream::OPERATION,
        example: ExecuteParams { target_id: "org.example.App.desktop".into(), action: ApplicationAction::Activate, window_id: None, desktop_action_id: None, expected_revision: Some(1), workspace_id: Some("2".into()), launch_target: Default::default(), request_id: None },
    }
    OperationStatus {
        name: "applications.operation.status", params: OperationStatusParams, result: OperationResult, handler: operation_status,
        reply: |operation_status| Reply::OperationStatus { operation_status }, response_key: "operation_status",
        policy: READ, stream: stream::OPERATION,
        example: OperationStatusParams { operation_id: "operation-example".into() },
    }
    Persistence {
        name: "applications.persistence", params: Value, result: persistence::Persistence, handler: persistence,
        reply: |persistence| Reply::Persistence { persistence }, response_key: "persistence",
        policy: READ, stream: stream::PERSISTENCE, example: json!({}),
    }
    ChoosePersistence {
        name: "applications.persistence.choose", params: Choose, result: persistence::Persistence, handler: choose_persistence,
        reply: |persistence| Reply::Persistence { persistence }, response_key: "persistence",
        policy: EFFECT, stream: stream::PERSISTENCE,
        example: Choose { question: 1_767_139_200_000, choice: persistence::Choice::RestoreSnapshot },
    }
    UpdateSettings {
        name: "applications.settings.update", params: UpdateSettingsParams, result: Settings, handler: update_settings,
        reply: |settings| Reply::Settings { settings }, response_key: "settings",
        policy: EFFECT, stream: stream::APPLICATIONS,
        example: UpdateSettingsParams { target_id: "org.example.App.desktop".into(), category: Some(Some("code".into())), new_workspace: None, autostart: None },
    }
}

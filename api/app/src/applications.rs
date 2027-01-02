//! The one table of this api.
//!
//! The daemon implements [`Handler`]. A caller names the unit struct of a method or of a
//! stream.
use crate::{
    examples,
    kept::{HistoryAnswer, Kept},
    model::{
        ApplicationEnergyOverview, ApplicationPage, ApplicationResourceHistory, OperationResult,
        OperationStatus as Status, Settings,
    },
    params::{
        AnswerHistoryParams, ApplicationAction, CatalogParams, EnergyOverviewParams, ExecuteParams,
        OperationParams, QueryParams, ResourceHistoryParams, UpdateSettingsParams,
    },
    refusals::{NoEnergy, NoHistory, NoOperation, NotAnswered, NotBegun, NotChanged},
    software::Snapshot,
};
use shelllist_daemon_core::{
    ExecutionMode, MethodPolicy, Sensitivity,
    persistence::{Choice, Choose, NotChosen},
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
    on: socket;
    daemons: [crate::AppDaemon];
    table: 0;
    methods {
        /// What is installed, by which package, and which release there is.
        Catalog {
            name: "applications.catalog", params: CatalogParams, result: Snapshot,
            handler: catalog, policy: READ, example: CatalogParams::default(),
            result_example: examples::snapshot(),
        }
        Query {
            name: "applications.query", params: QueryParams, result: ApplicationPage,
            handler: query, policy: READ,
            example: QueryParams { query: "edi".into(), generation: 1, ..QueryParams::default() },
            result_example: examples::page(),
        }
        /// Names everything that a page can show. Another number means: ask again.
        Revision {
            name: "applications.revision", params: (), result: u64,
            handler: revision, policy: READ, example: (),
        }
        /// The oldest point first. The summary is about the whole window, whatever the page.
        History {
            name: "applications.history", params: ResourceHistoryParams,
            result: ApplicationResourceHistory, refuses: NoHistory,
            handler: history, policy: READ,
            example: ResourceHistoryParams {
                since_ms: Some(0), until_ms: Some(15_000), cursor: Some(examples::cursor()),
                ..ResourceHistoryParams::of("org.example.App.desktop")
            },
            result_example: examples::history(),
        }
        EnergyOverview {
            name: "applications.energyOverview", params: EnergyOverviewParams,
            result: ApplicationEnergyOverview, refuses: NoEnergy,
            handler: energy_overview, policy: READ,
            example: EnergyOverviewParams { since_ms: 0, limit: 20 },
            result_example: examples::energy(),
        }
        /// Reads the desktop entries and the windows again, and then it is a query.
        Refresh {
            name: "applications.refresh", params: QueryParams, result: ApplicationPage,
            handler: refresh, policy: EFFECT, example: QueryParams::default(),
        }
        /// Answers when the operation is accepted. What becomes of it comes after the
        /// answer, to its end. Also an operation that is over already, for a `request_id`
        /// that was sent before, is answered like this.
        Execute {
            name: "applications.execute", params: ExecuteParams, result: OperationResult,
            refuses: NotBegun, then: Operation, handler: execute, policy: OPERATION,
            example: ExecuteParams {
                expected_revision: Some(1), workspace_id: Some("2".into()),
                ..ExecuteParams::of("org.example.App.desktop", ApplicationAction::Activate)
            },
            result_example: examples::operation(Status::Completed),
        }
        OperationStatus {
            name: "applications.operation.status", params: OperationParams,
            result: OperationResult, refuses: NoOperation,
            handler: operation_status, policy: READ,
            example: OperationParams { operation_id: "operation-example".into() },
        }
        /// Ends an operation that is under way. To stop watching it does not. What was
        /// handed over already goes on: a program that was started, a window that was asked
        /// to close.
        CancelOperation {
            name: "applications.operation.cancel", params: OperationParams,
            result: OperationResult, refuses: NoOperation,
            handler: cancel_operation, policy: EFFECT,
            example: OperationParams { operation_id: "operation-example".into() },
        }
        /// Whether the daemon can keep its data.
        Persistence {
            name: "applications.persistence", params: (), result: Kept,
            handler: persistence, policy: READ, example: (),
            result_example: examples::preferences_broken(),
        }
        /// The person's answer about the preferences.
        ChoosePersistence {
            name: "applications.persistence.choose", params: Choose,
            result: Kept, refuses: NotChosen,
            handler: choose_persistence, policy: EFFECT,
            example: Choose {
                question: 1_767_139_200_000,
                choice: Choice::RestoreSnapshot,
            },
        }
        /// The person's answer about the history. It can be changed from waiting to beginning
        /// empty for as long as the question is there.
        AnswerHistory {
            name: "applications.history.answer", params: AnswerHistoryParams,
            result: Kept, refuses: NotAnswered,
            handler: answer_history, policy: EFFECT,
            example: AnswerHistoryParams {
                question: 1_767_052_800_000,
                answer: HistoryAnswer::BeginEmpty,
            },
        }
        UpdateSettings {
            name: "applications.settings.update", params: UpdateSettingsParams, result: Settings,
            refuses: NotChanged, handler: update_settings, policy: EFFECT,
            example: UpdateSettingsParams {
                target_id: "org.example.App.desktop".into(),
                category: Some(Some("code".into())),
                ..UpdateSettingsParams::default()
            },
            result_example: examples::settings(),
        }
    }
    streams {
        /// Names the entries, their preferences and what runs, but not the windows. Another
        /// number means: ask again. The numbers are of this connection: after a new one, ask
        /// again whatever the number is.
        Changed {
            name: "applications.changed", state: u64, handler: changed, example: 41,
        }
        /// The same for the windows.
        WindowsChanged {
            name: "windows.changed", state: u64, handler: windows_changed, example: 42,
        }
        /// The same for [`Catalog`].
        CatalogChanged {
            name: "applications.catalog.changed", state: u64, handler: catalog_changed,
            example: 43,
        }
        /// The number of the last reading of what the applications use. Whoever watches this
        /// one is what makes the daemon read every two seconds and keep the history finely,
        /// for as long as there is at least one. So watch it while the usage is visible, and
        /// stop when it no longer is.
        ResourcesChanged {
            name: "applications.resources.changed", state: u64, handler: resources_changed,
            example: 7,
        }
        PersistenceChanged {
            name: "applications.persistence.changed", state: Kept,
            handler: persistence_changed, example: examples::history_unreadable(),
        }
        /// One operation that was begun on this connection, from how it is now to its end.
        /// The part is its `id`.
        Operation {
            name: "applications.operation", part: String,
            part_example: "operation-example".into(), state: OperationResult,
            refuses: NoOperation,
            handler: operation,
            example: examples::operation(Status::Running),
        }
    }
}

//! What goes on after its answer, and the log of the daemon.
//!
//! An operation belongs to the connection that began it, and is cancelled when that ends. To
//! stop watching it does not end it.
use crate::{
    EFFECT, READ, examples,
    params::{LogsParams, OperationParams},
    refusals::{NoLogs, NoOperation},
    replies::{LogPage, RequestStatus},
};

shelllist_daemon_core::declare_api! {
    on: socket;
    daemons: [crate::NmDaemon];
    table: 2;
    methods {
        /// Where an operation is. For a connect also how it ended, for five minutes: whoever
        /// missed the end of one must ask here before connecting again.
        Status {
            name: "operation.status", params: OperationParams, result: RequestStatus,
            handler: operation_status, policy: READ,
            example: OperationParams { request_id: "connect-1".into() },
            result_example: examples::finished(),
        }
        /// Asks an operation to end. What it had begun is undone after this answer; its
        /// stream says when it is over, and how.
        Cancel {
            name: "operation.cancel", params: OperationParams, result: (), refuses: NoOperation,
            handler: operation_cancel, policy: EFFECT,
            example: OperationParams { request_id: "connect-1".into() },
        }
        /// A page of the log that the daemon keeps.
        Logs {
            name: "daemon.logs", params: LogsParams, result: LogPage, refuses: NoLogs,
            handler: daemon_logs, policy: READ, example: LogsParams::default(),
            result_example: examples::logs(),
        }
    }
    streams {}
}

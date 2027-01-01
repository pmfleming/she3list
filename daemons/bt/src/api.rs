//! What became of a request, in the words of `bt-api`.
use std::sync::Arc;

use anyhow::Error;
use bt_api::{
    ApiError,
    model::Snapshot,
    replies::{Refusal, Reply, answer},
};
use serde_json::Value;

use crate::backend::{BackendError, BackendErrorKind, BluetoothBackend};

pub(crate) mod adapter;

/// What the daemon answers.
pub(crate) type Answer<T = Reply> = Result<T, Refusal>;

/// The snapshot of `backend` as the reply to a change has it, for the command line.
pub async fn probe(backend: &dyn BluetoothBackend) -> Value {
    let method = "bluetooth.snapshot";
    let reply = changed(method, backend.snapshot().await);
    let reply = reply.map(|snapshot| Reply::Changed { snapshot });
    log(method, &reply);
    answer(reply)
}

/// What a method answers that changed something by way of the backend.
pub(crate) fn changed(method: &str, result: anyhow::Result<Snapshot>) -> Answer<Arc<Snapshot>> {
    result.map(Arc::new).map_err(|cause| {
        tracing::warn!(%method, error = %cause, error_chain = %format!("{cause:#}"), "backend API request failed");
        failure(&cause).into()
    })
}

/// The kind of a failure survives the context that was put around it.
pub(crate) fn failure(error: &Error) -> ApiError {
    let kind = error
        .chain()
        .find_map(|cause| cause.downcast_ref::<BackendError>())
        .map_or(BackendErrorKind::OperationFailed, |error| error.kind);
    kind.code()
        .error(format!("{error:#}"))
        .with_retryable(kind.retryable())
}

/// Logs how a request ended, without the request or the snapshot.
pub(crate) fn log(action: &str, answer: &Answer) {
    match answer {
        Ok(_) => tracing::info!(%action, "request completed"),
        Err(Refusal { error, .. }) => tracing::warn!(
            %action,
            code = %error.code,
            message = %error.message,
            "request returned an error"
        ),
    }
}

//! Sends what the daemon's own work says of itself, as the events of `nm-api`.
use std::borrow::Cow;
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::Result;
use nm_api::events::{About, Data, Event, Failed, Stopped};
use nm_api::registry::Stream;
use nm_api::replies::{Started, StartedStatus};
// Keep existing domain-worker signatures; this destination is transport-neutral.
use shelllist_daemon_tokio::EventEmitter as SignalEmitter;

use crate::error::{ErrorCode, ErrorOperation, ErrorReport, best_effort, ensure_domain};

pub(crate) fn request_event(request_id: &str, data: impl Into<Data>) -> Event {
    Event::new(About::Request(request_id.into()), data)
}

pub(crate) fn subscription_event(subscription_id: &str, data: impl Into<Data>) -> Event {
    Event::new(About::Subscription(subscription_id.into()), data)
}

/// Sends an event, and says when its receiver is gone.
pub(crate) fn send(emitter: &SignalEmitter<'_>, event: Event) -> Result<()> {
    let stream = event.data.stream();
    emitter
        .emit_sync(nm_api::INTERFACE, stream.as_str(), event.into_value())
        .map_err(|error| ensure_domain(ErrorOperation::EmitEvent, error))
}

/// Sends an event; a receiver that is gone is only logged.
pub(crate) fn publish(emitter: &SignalEmitter<'_>, event: Event) {
    best_effort(
        format!("failed to emit an event of {}", event.data.stream()),
        || send(emitter, event),
    );
}

/// The reply to a call whose work goes on after it.
pub(crate) fn started(stream: Stream, request_id: String, message: &'static str) -> Started {
    Started {
        status: StartedStatus::Started,
        request_id,
        stream,
        message: Cow::Borrowed(message),
    }
}

/// How the work of one stream ends when it does not succeed.
pub(crate) struct Endings<E> {
    pub(crate) operation: ErrorOperation,
    pub(crate) failed: fn(Failed) -> E,
    pub(crate) cancelled: fn(Stopped) -> E,
    pub(crate) cancellation_message: &'static str,
}

pub(crate) struct OperationEvents<'a, 'e> {
    emitter: &'a SignalEmitter<'e>,
    request_id: &'a str,
}

impl<'a, 'e> OperationEvents<'a, 'e> {
    pub(crate) fn new(emitter: &'a SignalEmitter<'e>, request_id: &'a str) -> Self {
        Self {
            emitter,
            request_id,
        }
    }

    pub(crate) fn event(&self, data: impl Into<Data>) {
        publish(self.emitter, request_event(self.request_id, data));
    }

    /// Publish an operation's terminal event. A success that lands after
    /// cancellation is rolled back first and reported as cancelled.
    pub(crate) fn finish<T, E: Into<Data>>(
        &self,
        result: Result<T>,
        cancellation: &AtomicBool,
        rollback: impl FnOnce(&T),
        succeeded: impl FnOnce(T) -> E,
        endings: &Endings<E>,
    ) {
        match result {
            Ok(result) if cancellation.load(Ordering::Relaxed) => {
                rollback(&result);
                self.event((endings.cancelled)(endings.cancellation_message.into()));
            }
            Ok(result) => self.event(succeeded(result)),
            Err(error) => self.error(&error, endings),
        }
    }

    pub(crate) fn error<E: Into<Data>>(&self, error: &anyhow::Error, endings: &Endings<E>) {
        let report = ErrorReport::from_error(error, endings.operation);
        if report.code == ErrorCode::Cancelled {
            tracing::info!(
                request_id = self.request_id,
                operation = %endings.operation,
                "emitting operation cancellation"
            );
            self.event((endings.cancelled)(endings.cancellation_message.into()));
        } else {
            tracing::warn!(
                request_id = self.request_id,
                operation = %endings.operation,
                code = ?report.code,
                message = %report.message,
                "emitting operation failure"
            );
            self.event((endings.failed)(report.failure().into()));
        }
    }
}

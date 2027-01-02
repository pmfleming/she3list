//! Tokio and session D-Bus infrastructure shared by Shelllist daemons.

#[cfg(test)]
mod transport_tests;

mod abandoned;
mod blocking;
mod dbus;
pub use blocking::{BlockingLane, LaneError, LaneShutdown};
mod event;
pub use event::EventEmitter;
mod file;
mod forward;
pub mod frames;
mod jsonl;
mod notify_socket;
pub use notify_socket::{notify_socket, take_notify_socket};
mod socket;
pub use file::write_bytes_atomic_async;
pub use forward::{BroadcastEvent, WatchPhase, emit_event_body, forward_broadcast, forward_watch};
pub use socket::{
    JsonPayload, JsonlListener, JsonlSocketConfig, LocalJsonlService, SocketSession,
    TextJsonlService, TextService,
};
mod output_actor;
mod owner;
pub use owner::{OwnerLossError, OwnerLossMonitor, OwnerLossReceiver};
mod restart_wait;
mod resume;
mod service;
mod serving;
mod shutdown;
pub use service::{Admitted, ServiceBoundary};
mod task;

pub use resume::{
    ResumeDetector, SleepObservation, SleepTransitionDetector, monitor_resumes,
    monitor_sleep_transitions, suspend_offset,
};
pub use task::{AbortOnDrop, TaskGroup, catch_task, spawn_named};
mod subscription;

pub use dbus::{JsonDbusClient, directed_emitter};
pub use jsonl::{JsonlClientConfig, run_jsonl_client, run_jsonl_client_with_input_limit};
pub use output_actor::{
    BasicCorrelation, CorrelationPolicy, EventCorrelation, TrackedId, TrackedKind,
};
pub use shutdown::Shutdown;
pub use subscription::{OwnedTaskRegistry, TaskAdmissionError, TaskLimits};

mod polkit;
pub use polkit::authorize_polkit;

//! Runtime-independent infrastructure shared by Shelllist daemons.

pub mod blocking_caller;
mod call_shape;
mod caller;
mod contract;
mod decimal;
pub use blocking_caller::{BlockingCaller, CannotConnect, NoAnswer};
pub use call_shape::{CallShape, WatchShape};
pub use caller::{
    ReceivedEvent, ServerMessage, TransportRefusal, WireError, read_body, read_result,
};
pub use contract::{
    CONTRACT_VERSION, Call, CallError, CallTo, ExecutionMode, MethodPolicy, Sensitivity, Target,
    method_schemas,
};
pub use decimal::fixed_decimal;
mod endpoint;
mod envelope;
mod file;
mod jsonl_wire;
mod operation;
mod protocol;
mod read_buffer;
pub use read_buffer::ReadBuffer;
pub mod socket;
pub mod watch;
pub mod wire;
pub mod workspace_wire;
pub use operation::{
    OperationAdmissionError, OperationLimits, OwnedOperation, OwnedOperations, RecentResults,
};
mod state;
pub use file::{
    AtomicFilePolicy, StagedFile, parent_directory, read_bytes_bounded, sync_parent,
    write_bytes_atomic,
};

pub use endpoint::{DaemonEndpoint, IdSequence};
pub use envelope::{ApiError, ApiIdentity, Correlation, error, success};
pub use jsonl_wire::{
    ClientMessage, ClientRequest, ClientRoute, DEFAULT_JSONL_REQUEST_BYTES,
    MAX_JSONL_REQUEST_BYTES, RouteKind, addressed_message, event_message, protocol_error_message,
    response_error_message, response_message, shutdown_message, transport_error_message,
};
pub use protocol::{fixture_names, load_fixture, registry_names, validate_unique_names};
pub use state::{
    AtomicWritePolicy, StateError, XdgRoot, read_json, resolve_xdg_path, resolve_xdg_root,
    write_json_atomic,
};

//! What the programs of the bar start; the daemons themselves are in crates of their own.
pub use bar_daemon_core::{
    AgendaMaintenance, WorkspaceCommand, component, inspect_lock, run_agenda_maintenance, run_idle,
    run_idle_sleep, run_workspace_command, sleep_diagnostics,
};
pub use bar_status::run as run_daemon;

//! The address at which systemd hears this daemon, and nobody else.
//!
//! It comes in `NOTIFY_SOCKET`, and every program that is started would inherit that and could
//! speak to systemd in the name of the daemon. So the daemon takes it out of its environment
//! before it does anything else.
use std::{
    env,
    ffi::{OsStr, OsString},
    sync::OnceLock,
};

pub(crate) const NOTIFY_SOCKET: &str = "NOTIFY_SOCKET";

static TAKEN: OnceLock<Option<OsString>> = OnceLock::new();

/// Takes `NOTIFY_SOCKET` out of the environment and keeps it for
/// [`Shutdown::wait`](crate::Shutdown::wait). **The first call in `main` of every daemon**, in
/// a plain `fn main` before the runtime, whose threads `#[tokio::main]` would have started:
///
/// ```no_run
/// fn main() {
///     shelllist_daemon_tokio::take_notify_socket();
///     start()
/// }
///
/// #[tokio::main]
/// async fn start() {}
/// ```
///
/// When there are threads already it does nothing, because the environment cannot be changed
/// safely then. [`Shutdown::wait`](crate::Shutdown::wait) warns of that, and systemd is told
/// nothing.
pub fn take_notify_socket() {
    // Each thread is one entry.
    let threads = std::fs::read_dir("/proc/self/task").map(Iterator::count);
    if !threads.is_ok_and(|count| count == 1) {
        return;
    }
    let socket = env::var_os(NOTIFY_SOCKET);
    // SAFETY: nobody else reads or writes the environment meanwhile. This is the only thread,
    // and only this one could start another.
    #[allow(unsafe_code)]
    unsafe {
        env::remove_var(NOTIFY_SOCKET);
    }
    keep(socket);
}

pub(crate) fn keep(socket: Option<OsString>) {
    let _ = TAKEN.set(socket);
}

/// What [`take_notify_socket`] has taken. Only a program in whose place this process goes on,
/// by `exec`, may be given it.
#[must_use]
pub fn notify_socket() -> Option<&'static OsStr> {
    TAKEN.get()?.as_deref()
}

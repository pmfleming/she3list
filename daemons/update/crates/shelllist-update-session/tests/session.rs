//! The daemon as a process, over its socket, beside a worker and a root that are played. It
//! reads and writes nothing of this computer.
#[path = "session/declarations.rs"]
mod declarations;
#[path = "session/healthy_minute.rs"]
mod healthy_minute;
#[path = "session/installed.rs"]
mod installed;
#[path = "session/notifications.rs"]
mod notifications;
#[path = "session/root.rs"]
mod root;
#[path = "session/socket.rs"]
mod socket;
mod support;

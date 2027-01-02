//! The daemon as its callers meet it: a process with its socket. Everything around it is made
//! up, see `support`.
#[path = "session/commands.rs"]
mod commands;
#[path = "session/declarations.rs"]
mod declarations;
#[path = "session/files.rs"]
mod files;
#[path = "session/healthy_minute.rs"]
mod healthy_minute;
#[path = "session/in_process.rs"]
mod in_process;
#[path = "session/payload.rs"]
mod payload;
#[path = "session/refusals.rs"]
mod refusals;
#[path = "session/socket.rs"]
mod socket;
mod support;

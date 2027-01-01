//! The one connection that the worker is started for.
//!
//! systemd accepts it and starts a worker for it, or a program of the session starts the
//! worker with one end of a pair. Either way it is the standard input.
use anyhow::{Context, Result};
use std::os::fd::AsFd;
use tokio::net::UnixStream;

pub fn accepted() -> Result<UnixStream> {
    let descriptor = std::io::stdin().as_fd().try_clone_to_owned()?;
    let stream = std::os::unix::net::UnixStream::from(descriptor);
    stream
        .local_addr()
        .context("The standard input is not a connection")?;
    stream.set_nonblocking(true)?;
    Ok(UnixStream::from_std(stream)?)
}

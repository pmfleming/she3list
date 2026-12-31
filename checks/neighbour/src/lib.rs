//! Stands in for a daemon.
//!
//! In the monorepo the shell and the daemons share a workspace, and every daemon
//! uses zbus with its `tokio` feature. `cargo build --workspace` gives a package
//! the features all members ask for, so the shell then gets a zbus with both
//! runtimes. `ui/platform/tests/bus.rs` checks that the shell's D-Bus still works
//! in that build. Delete this crate when real daemons are in the workspace.

/// How many names the bus at `address` has, asked the way a daemon asks.
pub async fn names(address: &str) -> zbus::Result<usize> {
    let connection = zbus::connection::Builder::address(address).build().await?;
    let bus = zbus::fdo::DBusProxy::new(&connection).await?;
    Ok(bus.list_names().await?.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A daemon must not notice the shell's features either.
    #[tokio::test]
    async fn a_missing_bus_is_an_error() {
        assert!(names("unix:path=/nonexistent").await.is_err());
    }
}

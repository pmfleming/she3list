//! Asks the running daemon to measure and then to clean everything that it finds eligible, or
//! only what belongs to the owners that are named, and prints what became of it. With
//! `--as-measured` it takes what was measured last. It is for the
//! check in a virtual machine; for people there is the shell.
use anyhow::{Context as _, Result, anyhow, ensure};
use shelllist_daemon_core::{BlockingCaller, api::Daemon as _};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};
use storage_api::{
    StorageDaemon,
    params::CleanParams,
    storage::{Clean, History, State},
};

const PATIENCE: Duration = Duration::from_secs(30);

fn main() -> Result<()> {
    // On a full disk there is no room for a new inventory, before that and after that.
    let mut owners: Vec<PathBuf> = std::env::args_os().skip(1).map(Into::into).collect();
    let as_measured = owners.iter().any(|it| it == Path::new("--as-measured"));
    owners.retain(|it| it != Path::new("--as-measured"));
    let directory = std::env::var_os("XDG_RUNTIME_DIR").context("XDG_RUNTIME_DIR")?;
    let directory = PathBuf::from(directory);
    if !as_measured {
        storage_daemon::report::scan(&directory)?;
    }
    let socket = directory.join(format!("{}.sock", StorageDaemon::SOCKET));
    let connected = BlockingCaller::connect(StorageDaemon, &socket, PATIENCE);
    let mut daemon = connected.map_err(|error| anyhow!("{error}"))?;
    let state = daemon.call::<State>(&(), PATIENCE);
    let state = state.map_err(|error| anyhow!("{error}"))?;
    let asked = CleanParams {
        revision: state.inventory.context("no inventory")?,
        owners: (!owners.is_empty()).then_some(owners),
    };
    let begun = daemon.call::<Clean>(&asked, PATIENCE);
    begun.map_err(|error| anyhow!("{error}"))?;
    let error = loop {
        let state = daemon.call::<State>(&(), PATIENCE);
        let state = state.map_err(|error| anyhow!("{error}"))?;
        if state.work.is_none() {
            break state.error;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let history = daemon.call::<History>(&(), PATIENCE);
    let history = history.map_err(|error| anyhow!("{error}"))?;
    println!("{:?}", history.first().context("no history")?);
    println!("{error:?}");
    ensure!(as_measured || error.is_none(), "{error:?}");
    Ok(())
}

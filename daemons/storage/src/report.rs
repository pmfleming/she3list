//! `storage-daemon scan`: asks the daemon to measure, and prints what it found.
use anyhow::{Context as _, Result, anyhow, bail};
use shelllist_daemon_core::{
    BlockingCaller,
    api::{CallTo, Daemon as _},
    socket::Refused,
};
use std::{
    fmt::{Debug, Write as _},
    path::Path,
    time::Duration,
};
use storage_api::{
    StorageDaemon,
    model::{BegunBy, Category, Inventory, Reason, State},
    refusals::Busy,
    storage,
};

/// How long the daemon may take for an answer. None of them waits for the measuring.
const PATIENCE: Duration = Duration::from_secs(30);
/// How often it is asked whether it is done.
const BETWEEN: Duration = Duration::from_millis(500);
/// The places with the most in them. The rest is summed up.
const PLACES: usize = 20;

/// Waits until the daemon has measured, which takes minutes.
///
/// # Errors
/// When there is no daemon, when it is at work already, and when it could not measure.
pub fn scan(runtime_dir: &Path) -> Result<String> {
    let socket = runtime_dir.join(format!("{}.sock", StorageDaemon::SOCKET));
    let mut daemon = BlockingCaller::connect(StorageDaemon, &socket, PATIENCE)
        .map_err(|error| anyhow!("storage-daemon: {error}"))?;
    let before = ask::<storage::State>(&mut daemon)?.inventory;
    match daemon.call::<storage::Scan>(&(), PATIENCE) {
        Ok(()) => {}
        Err(shelllist_daemon_core::NoAnswer::Refused(Refused::Said(Busy::Running))) => {
            bail!("an inventory or a cleanup is under way already")
        }
        Err(error) => bail!("storage-daemon: {error}"),
    }
    let after = loop {
        let state = ask::<storage::State>(&mut daemon)?;
        if state.work.is_none_or(|it| it.begun_by != BegunBy::Person) {
            break state;
        }
        std::thread::sleep(BETWEEN);
    };
    if after.inventory == before {
        let why = after.error.as_deref().unwrap_or("it was ended");
        bail!("not measured: {why}");
    }
    let inventory = ask::<storage::Inventory>(&mut daemon)?;
    let inventory = inventory.context("storage-daemon has no inventory")?;
    Ok(text(&after, &inventory))
}

fn ask<C>(daemon: &mut BlockingCaller<StorageDaemon>) -> Result<C::Result>
where
    C: CallTo<StorageDaemon, Params = ()>,
    C::Refused: Debug,
{
    let answer = daemon.call::<C>(&(), PATIENCE);
    answer.map_err(|error| anyhow!("storage-daemon: {error}"))
}

/// An inventory for somebody to read.
#[must_use]
pub fn text(state: &State, inventory: &Inventory) -> String {
    let mut out = String::new();
    let space = inventory.filesystem;
    let _ = writeln!(
        out,
        "{} used and {} available of {}",
        size(space.used),
        size(space.available),
        size(space.total)
    );
    let _ = writeln!(out, "\nWhere it is:");
    let (shown, rest) = inventory.usage.split_at(PLACES.min(inventory.usage.len()));
    for row in shown {
        let least = if row.partial { ", at least" } else { "" };
        let (bytes, what) = (size(row.bytes), category(row.category));
        let _ = writeln!(out, "{bytes:>12}  {} ({what}{least})", row.path.display());
    }
    if !rest.is_empty() {
        let bytes = size(rest.iter().map(|row| row.bytes).sum());
        let _ = writeln!(out, "{bytes:>12}  in {} more places", rest.len());
    }
    let eligible = inventory.candidates.iter().filter(|it| it.eligible);
    let (count, bytes) = eligible
        .clone()
        .fold((0, 0), |(count, bytes), it| (count + 1, bytes + it.bytes));
    let _ = writeln!(
        out,
        "\nA cleanup would take {} of {count} caches:",
        size(bytes)
    );
    for it in eligible {
        let (bytes, why) = (size(it.bytes), reason(&it.reason));
        let _ = writeln!(out, "{bytes:>12}  {} ({why})", it.path.display());
    }
    if !inventory.complete {
        let _ = writeln!(out, "\nNot everything was measured:");
    }
    for error in &inventory.errors {
        let _ = writeln!(out, "  {error}");
    }
    if !inventory.observation_notes.is_empty() {
        let _ = writeln!(out, "\nTo know:");
    }
    for note in &inventory.observation_notes {
        let _ = writeln!(out, "  {note}");
    }
    if let Some(error) = &state.error {
        let _ = writeln!(out, "\n{error}");
    }
    out
}

fn size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["KiB", "MiB", "GiB", "TiB"];
    let mut value = bytes as f64 / 1024.0;
    let mut unit = UNITS[0];
    for larger in &UNITS[1..] {
        if value < 1024.0 {
            break;
        }
        value /= 1024.0;
        unit = larger;
    }
    format!("{value:.1} {unit}")
}

const fn category(category: Category) -> &'static str {
    match category {
        Category::Projects => "projects",
        Category::Shared => "shared caches",
        Category::Preserved => "left alone",
        Category::QualityRuns => "evidence of quality runs",
        Category::AgentScratch => "agent sessions",
        Category::ManagedElsewhere => "managed elsewhere",
        Category::NotMeasured => "not measured",
    }
}

/// Only for what is eligible; the others are not listed.
const fn reason(reason: &Reason) -> &'static str {
    match reason {
        Reason::RetentionExpired => "not used for long",
        Reason::OverBudget => "over the budget",
        Reason::DiskSpaceLow => "space is low",
        Reason::UnitsCold => "units not used for long",
        _ => "eligible",
    }
}

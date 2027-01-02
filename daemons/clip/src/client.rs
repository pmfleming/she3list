//! The commands that ask the running daemon. They block, and need no runtime.
use std::{
    fmt,
    io::Read as _,
    ops::ControlFlow,
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use clip_api::{
    ClipDaemon, MAX_CONTENT_BYTES,
    clipboard::{Interactive, Publish, PublishFiles},
    model::OperationStatus,
    params::{
        FilePath, FileSelection, FileSelectionOperation, InteractiveScreenshot, PublishParams,
        ScreenshotMode,
    },
};
use shelllist_daemon_core::{
    BlockingCaller, NoAnswer,
    api::Daemon as _,
    socket::{Ended, Event, Secret},
};

/// So long a command waits for an answer. Nobody is asked anything meanwhile.
const PATIENCE: Duration = Duration::from_secs(5);
/// A large content takes longer.
const PATIENCE_TO_PUBLISH: Duration = Duration::from_secs(30);

fn connect(runtime_dir: Option<&Path>) -> Result<BlockingCaller<ClipDaemon>> {
    let runtime_dir = runtime_dir.context("XDG_RUNTIME_DIR is not set")?;
    let socket = runtime_dir.join(ClipDaemon::SOCKET).with_extension("sock");
    BlockingCaller::connect(ClipDaemon, &socket, PATIENCE).context("no clip-daemon")
}

/// Whoever reads this decides whether to try again.
fn no_answer<E: fmt::Debug>(why: NoAnswer<E>) -> anyhow::Error {
    if why.nothing_happened() {
        anyhow::anyhow!("nothing was done: {why}")
    } else {
        anyhow::anyhow!("{why}; look before you repeat it")
    }
}

/// Puts what comes from `content` on the clipboard.
pub fn publish(
    runtime_dir: Option<&Path>,
    mime: String,
    content: impl std::io::Read,
) -> Result<()> {
    let mut bytes = Vec::new();
    let most = MAX_CONTENT_BYTES as u64;
    content.take(most + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(
        bytes.len() <= MAX_CONTENT_BYTES,
        "stdin exceeds the hard clipboard limit of {MAX_CONTENT_BYTES} bytes"
    );
    let bytes = Secret::new(bytes.into());
    let content = PublishParams { mime, bytes };
    let published = connect(runtime_dir)?.call::<Publish>(&content, PATIENCE_TO_PUBLISH);
    published.map(drop).map_err(no_answer)
}

/// Puts files on the clipboard, as a file manager does.
pub fn publish_files(
    runtime_dir: Option<&Path>,
    operation: FileSelectionOperation,
    paths: Vec<PathBuf>,
) -> Result<()> {
    let paths = paths.into_iter().map(FilePath::new).collect();
    let selection = FileSelection { operation, paths };
    let published = connect(runtime_dir)?.call::<PublishFiles>(&selection, PATIENCE);
    published.map(drop).map_err(no_answer)
}

/// Lets the person take a screenshot, and stays until they have. The connection has to stay
/// too: what was begun on it ends with it. Success is a picture on the clipboard, not only
/// that it was begun.
pub fn screenshot(runtime_dir: Option<&Path>, screen: bool, annotate: bool) -> Result<()> {
    let mode = if screen {
        ScreenshotMode::Screen
    } else {
        ScreenshotMode::Region
    };
    let request = InteractiveScreenshot { mode, annotate };
    let mut daemon = connect(runtime_dir)?;
    let begun = daemon.call_then::<Interactive>(&request, PATIENCE);
    let (mut last, following) = begun.map_err(no_answer)?;
    let ended = following.watch(|event| {
        if let Event::State(state) = event {
            last = state;
        }
        ControlFlow::Continue(())
    });
    let ended = ended.map_err(no_answer)?;
    anyhow::ensure!(
        last.status.is_over(),
        "Screenshot outcome unknown; do not replay ({})",
        if matches!(ended, Ended::Closing) {
            "the daemon stops"
        } else {
            "nothing more is told"
        }
    );
    anyhow::ensure!(
        last.status == OperationStatus::Completed,
        "Screenshot did not complete: {}",
        last.message
    );
    Ok(())
}

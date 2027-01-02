//! `bar-daemon workspace`, which the keys of the keyboard run.
use std::time::Duration;

use anyhow::{Context as _, Result, bail};
use bar_api::{
    CompositorDaemon,
    compositor::workspaces::{Command, Done, Run, Step, Which},
};
use shelllist_daemon_core::BlockingCaller;

const CONNECTS: Duration = Duration::from_secs(3);
/// The compositor is asked several times for some of it.
const ANSWERS: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum CommandKind {
    Create,
    Close,
    Next,
    Previous,
    Focus,
    Move,
}

fn step(command: CommandKind, workspace: Option<i64>, position: bool) -> Result<Step> {
    let which = || {
        let id = workspace.context("say which workspace")?;
        if !position {
            return Ok(Which::Id(id));
        }
        let position = id.try_into().context("no such position")?;
        anyhow::Ok(Which::Position(position))
    };
    let step = match command {
        CommandKind::Focus => return which().map(Step::Focus),
        CommandKind::Move => return which().map(Step::Move),
        CommandKind::Create => Step::Create,
        CommandKind::Close => Step::Close,
        CommandKind::Next => Step::Next,
        CommandKind::Previous => Step::Previous,
    };
    if workspace.is_some() {
        bail!("only focus and move take a workspace");
    }
    Ok(step)
}

fn sentence(done: &Done) -> String {
    match done {
        Done::Created(it) => format!("made workspace {}", it.lease.workspace_id),
        Done::Closing(it) => {
            let (windows, id) = (it.targets.len(), it.request.context.workspace_id);
            format!("asked {windows} windows of workspace {id} to close")
        }
        Done::Focused { workspace_id } => format!("workspace {workspace_id}"),
        Done::Moved { workspace_id } => format!("moved to workspace {workspace_id}"),
    }
}

/// Does it once. Without an answer nobody knows whether it was done, and it is not done again.
pub async fn run_command(
    command: CommandKind,
    monitor: Option<String>,
    workspace: Option<i64>,
    position: bool,
) -> Result<()> {
    let command = Command {
        step: step(command, workspace, position)?,
        monitor,
        request_id: Some(super::new_epoch()),
    };
    let socket = crate::paths::socket::<CompositorDaemon>()?;
    let asked = tokio::task::spawn_blocking(move || {
        let mut daemon = BlockingCaller::connect(CompositorDaemon, &socket, CONNECTS)?;
        anyhow::Ok(daemon.call::<Run>(&command, ANSWERS)?)
    });
    let done = asked.await?.context("workspace command failed")?;
    println!("{}", sentence(&done));
    Ok(())
}

#[cfg(test)]
mod tests {
    use bar_api::compositor::examples;

    use super::*;

    #[test]
    fn a_key_says_one_step_and_reads_one_line() {
        let position = |id| step(CommandKind::Focus, Some(id), true);
        assert_eq!(position(7).unwrap(), Step::Focus(Which::Position(7)));
        assert!(position(-1).is_err());
        let moved = step(CommandKind::Move, Some(7), false).unwrap();
        assert_eq!(moved, Step::Move(Which::Id(7)));
        assert!(step(CommandKind::Move, None, false).is_err());
        assert!(step(CommandKind::Next, Some(7), false).is_err());

        let made = Done::Created(Box::new(examples::reservation()));
        assert_eq!(sentence(&made), "made workspace 7");
        let closing = Done::Closing(examples::close_record());
        assert_eq!(
            sentence(&closing),
            "asked 1 windows of workspace 2 to close"
        );
    }
}

//! The build that nobody has pressed for: what is pending is built where the person has chosen
//! that, and not installed, so that an update finds it built.
use crate::{
    battery,
    building::{self, NoBuild, Wanted, may_build},
    config::Config,
    fs,
    job::{Job, Status, now},
    pending,
    process::{Interruption, Runner},
    system::System,
    update,
};
use anyhow::Result;
use shelllist_update_store::public::{background, keep_background};
use std::time::{Duration, Instant};
use tokio::time::sleep;
use update_api::{
    building::{BackgroundBuild, Battery, BuildState, Power},
    pending::PendingItem,
};

/// A folder with the links of each plan that was begun. They keep what was built.
const AHEAD: &str = "update/ahead";

/// How long a start of the unit waits for UPower to answer. After that the next start asks
/// again: that of UPower itself, of a check, or of mains power when it comes.
const WAITS: Duration = Duration::from_secs(10 * 60);

/// Whether the computer may build by itself now. Where UPower says nothing that counts as the
/// battery, and then this waits for an answer: mains power is there perhaps, and nothing else
/// starts the unit when that becomes known.
async fn may_begin(config: &Config, runner: &Runner) -> Result<bool> {
    let until = Instant::now() + WAITS;
    loop {
        // What the person has chosen can be another thing by now.
        let chosen = building::chosen(config)?;
        if !chosen.in_background {
            return Ok(false);
        }
        let (supply, silent) = building::supply(config, runner).await;
        building::tell(silent.as_ref());
        match may_build(Wanted::ByItself, chosen, supply) {
            Ok(()) => return Ok(true),
            Err(NoBuild::NotOnMains) if supply.power() == Power::Unknown => {}
            Err(_) => return Ok(false),
        }
        if Instant::now() > until {
            return Ok(false);
        }
        let another_look = async {
            if supply.battery() == Battery::Unknown {
                battery::answers(config).await;
            } else {
                // It is systemd that says nothing.
                sleep(battery::AGAIN).await;
            }
        };
        tokio::select! {
            () = another_look => {}
            _ = runner.interrupted() => return Ok(false),
        }
    }
}

/// Builds the system of the pending plan. Tools are not built: they are downloaded when it is
/// time.
///
/// How it ended is written down for each plan. One that was built or that failed is not begun
/// again by itself. One that was stopped is, also where nobody could write that down because
/// the computer lost its power.
///
/// It is in no lane, and no update waits for it: each looks at everything again. The one lock
/// that it holds says that it runs, for who turns it off.
pub async fn build(config: &Config, runner: &Runner) -> Result<()> {
    if !may_begin(config, runner).await? {
        return Ok(());
    }
    if fs::lock(&config.deployment_lock, false)?.is_none() {
        return Ok(());
    }
    let Ok(approval) = update::refusal(config) else {
        return Ok(());
    };
    let previous = pending::load(config).ok().flatten();
    let set = pending::compute(config, now(), previous.as_ref());
    let base = |it: &&PendingItem| it.kind == "input" || it.kind == "package";
    let items: Vec<_> = set.items.iter().filter(base).collect();
    let ledger = config.ledger();
    // What cannot be read is written anew.
    let last = background(&ledger).unwrap_or_else(|error| {
        eprintln!("The last build by itself cannot be read: {error:#}");
        None
    });
    let ahead = config.state_directory.join(AHEAD);
    fs::private_directory(&ahead)?;
    let directory = ahead.join(&set.id);
    let ended = last.as_ref().filter(|it| it.plan == set.id);
    let ended = ended.filter(|_| !items.is_empty()).map(|it| &it.state);
    let keep = match ended {
        Some(BuildState::Built) => directory.join("build-1").exists(),
        Some(BuildState::Failed { why }) => {
            eprintln!("This plan is not tried again by itself: {why}");
            true
        }
        Some(BuildState::Begun | BuildState::BatteryLow | BuildState::Stopped) | None => false,
    };
    for old in std::fs::read_dir(&ahead)? {
        let old = old?;
        if !keep || old.file_name() != *set.id {
            std::fs::remove_dir_all(old.path())?;
        }
    }
    if items.is_empty() {
        // Nothing is pending, so nothing is said of a build.
        return last.map_or(Ok(()), |_| keep_background(&ledger, None));
    }
    if keep {
        return Ok(());
    }
    let say = |state| {
        let (plan, since) = (set.id.clone(), now());
        keep_background(&ledger, Some(&BackgroundBuild { plan, state, since }))
    };
    // Until the end of this function.
    let Some(_runs) = building::begins(config).await? else {
        return Ok(());
    };
    say(BuildState::Begun)?;
    fs::private_directory(&directory)?;
    // Never saved: whoever watches the lanes sees no job.
    let mut status = Status::new(directory.join("status"), &Job::CheckOnly)?;
    let system = System {
        config,
        runner,
        status: &mut status,
    };
    let built = async {
        let prepared = update::prepare(&system, &approval, &items, now()).await?;
        update::build(&system, &prepared.stage, &directory).await
    };
    let Err(error) = built.await else {
        return say(BuildState::Built);
    };
    std::fs::remove_dir_all(&directory)?;
    match error.downcast_ref() {
        // The person has turned it off, which [`building::change`] writes down before it stops
        // anything. Else it stays "begun": it is tried again.
        Some(Interruption::Cancelled)
            if building::chosen(config).is_ok_and(|it| !it.in_background) =>
        {
            eprintln!("Building in the background was turned off; the build is stopped");
            say(BuildState::Stopped)
        }
        Some(Interruption::Cancelled) => Err(error),
        Some(Interruption::BatteryLow) => say(BuildState::BatteryLow),
        Some(Interruption::TimedOut) | None => {
            let why = format!("{error:#}").chars().take(4000).collect();
            say(BuildState::Failed { why })?;
            Err(error)
        }
    }
}

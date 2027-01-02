//! When something is built, and on what power.
use crate::{
    battery,
    config::Config,
    fs,
    job::now,
    process::{CommandFailure, Interruption, Runner},
};
use anyhow::{Context, Result, ensure};
use nix::fcntl::Flock;
use shelllist_daemon_core::socket::{Refused, Unknown};
use shelllist_daemon_tokio::frames::{refuse, say};
use shelllist_update_store::public::{self, background, keep_background};
use std::{
    fs::File,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use update_api::{
    building::{
        BackgroundBuild, Battery, BuildChange, BuildSettings, BuildState, BuildsSaved, Power,
        PowerWarning, StopWarning,
    },
    refusals::NotSaved,
};

/// Who wants a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// A person has pressed "Update", and has been told this about the power.
    ByHand(PowerWarning),
    /// The computer itself, after a check or when mains power has come.
    ByItself,
}

/// Why there is no build now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoBuild {
    /// The person has not chosen that the computer builds by itself.
    NotChosen,
    /// It is not on mains power. By itself the computer waits for that; a person is warned.
    NotOnMains,
    BatteryLow,
}

/// What the computer runs on now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Supply {
    power: Power,
    battery: Battery,
}

impl Supply {
    /// **Who cannot be asked is taken for the battery.** UPower alone says when a battery is
    /// low, so without it nobody can build on one safely, and mains power is not believed
    /// where UPower is silent: then the power is not known, which [`may_build`] takes for the
    /// battery.
    #[must_use]
    pub fn new(power: Power, battery: Battery) -> Self {
        let power = match (power, battery) {
            (Power::Mains, Battery::Unknown) => Power::Unknown,
            (power, _) => power,
        };
        Self { power, battery }
    }
    #[must_use]
    pub fn power(self) -> Power {
        self.power
    }
    #[must_use]
    pub fn battery(self) -> Battery {
        self.battery
    }
}

/// **The one place that says when there may be a build.** Everybody who builds asks here.
///
/// Where nobody knows the power it is not taken for mains power. To build on battery without a
/// word is what the person has not chosen, and one warning too many costs one press.
pub fn may_build(wanted: Wanted, chosen: BuildSettings, now: Supply) -> Result<(), NoBuild> {
    if wanted == Wanted::ByItself && !chosen.in_background {
        return Err(NoBuild::NotChosen);
    }
    if now.power == Power::Mains {
        return Ok(());
    }
    // Before any choice: what was begun would be stopped at once.
    if now.battery == Battery::Low {
        return Err(NoBuild::BatteryLow);
    }
    if chosen.on_battery || wanted == Wanted::ByHand(PowerWarning::Accepted) {
        return Ok(());
    }
    Err(NoBuild::NotOnMains)
}

/// What the computer runs on, and why that is not known where it is not.
pub async fn supply(config: &Config, runner: &Runner) -> (Supply, Option<anyhow::Error>) {
    let (power, battery) = tokio::join!(power(runner), battery::level(config));
    let supply = Supply::new(
        *power.as_ref().unwrap_or(&Power::Unknown),
        *battery.as_ref().unwrap_or(&Battery::Unknown),
    );
    (supply, battery.err().or(power.err()))
}

/// As systemd sees it, so that a computer without a battery is on mains power.
pub async fn power(runner: &Runner) -> Result<Power> {
    match runner.run::<&str>("systemd-ac-power", &[]).await {
        Ok(_) => Ok(Power::Mains),
        Err(error) => match error.downcast_ref::<CommandFailure>() {
            Some(CommandFailure { code: Some(1), .. }) => Ok(Power::Battery),
            _ => Err(error.context("systemd does not say what the computer runs on")),
        },
    }
}

/// Tells the journal when nobody says what the computer runs on, and when that is over: once
/// for each change, wherever in this program it is asked and however often.
pub fn tell(silent: Option<&anyhow::Error>) {
    static SILENT: AtomicBool = AtomicBool::new(false);
    let was_silent = SILENT.swap(silent.is_some(), Ordering::SeqCst);
    match silent {
        Some(error) if !was_silent => tracing::warn!(
            error = format!("{error:#}"),
            "what the computer runs on is not known, so it counts as the battery"
        ),
        None if was_silent => tracing::warn!("what the computer runs on is known again"),
        _ => {}
    }
}

/// What the person has chosen. Until somebody has, both are off.
pub fn chosen(config: &Config) -> Result<BuildSettings> {
    let chosen = public::builds(&config.ledger())?;
    Ok(chosen.unwrap_or_default())
}

pub fn choose(config: &Config, chosen: BuildSettings) -> Result<BuildSettings> {
    public::choose_builds(&config.ledger(), chosen)?;
    self::chosen(config)
}

/// Held by the build that the computer began by itself, for as long as it runs. The kernel lets
/// go of it with the process, however that ends.
const RUNS: &str = "update/build-runs.lock";
/// Held for the moment in which somebody decides whether there is such a build: by the build
/// that begins, and by whoever turns it off. So no build begins between the look and the word.
const DECIDES: &str = "update/build-decides.lock";
/// How long who turns it off waits to decide: less than the time that root has for an answer.
const A_MOMENT: Duration = Duration::from_secs(1);
/// A build has no such hurry. systemd ends root's program long before this, and with it
/// whatever it was deciding.
const ENOUGH: Duration = Duration::from_secs(30);

/// Lets one decide at a time.
pub fn decide(config: &Config, patience: Duration) -> Result<Flock<File>> {
    fs::private_directory(&config.state_directory.join("update"))?;
    let end = Instant::now() + patience;
    loop {
        if let Some(decides) = fs::lock(&config.state_directory.join(DECIDES), true)? {
            return Ok(decides);
        }
        ensure!(
            Instant::now() < end,
            "somebody else decides about the builds"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

/// The build begins, if it is still chosen and none runs. It runs until the lock is dropped.
pub async fn begins(config: &Config) -> Result<Option<Flock<File>>> {
    let config = config.clone();
    let begins = move || {
        let _decides = decide(&config, ENOUGH)?;
        if !chosen(&config)?.in_background {
            return Ok(None);
        }
        fs::lock(&config.state_directory.join(RUNS), true)
    };
    tokio::task::spawn_blocking(begins).await?
}

/// Keeps what the person wants from now on. To turn building in the background off stops the
/// build that runs, and needs a warning first. Where systemd does not take the stop, everything
/// is as it was before. Where this is told to end in the middle of it, systemd may have taken it:
/// then nobody knows, the setting stays off, and whoever asks again stops what is left.
///
/// An update that a person began is another thing: it holds nothing that is looked at here.
pub async fn change(config: &Config, runner: &Runner, change: BuildChange) -> Result<BuildsSaved> {
    let (decides, before, saved) = {
        let config = config.clone();
        tokio::task::spawn_blocking(move || keep(&config, change)).await??
    };
    if saved.stops
        && let Err(error) = runner.run("systemctl", &["--no-block", "stop", UNIT]).await
    {
        if error.is::<Interruption>() {
            let text = format!("nobody knows whether the build ends: {error:#}");
            tracing::warn!(error = text, "building in the background is off");
            let refused = Refused::<NotSaved>::Unknown(Unknown::Unconfirmed);
            return Err(refuse(refused, text));
        }
        choose(config, before)?;
        let text = format!("the build goes on: {error:#}");
        tracing::warn!(error = text, "building in the background stays as it was");
        return Err(say(NotSaved::NotStopped, text));
    }
    drop(decides);
    Ok(saved)
}

/// Writes it down, and says whether a build has to be stopped for it, and what was so before.
/// The build reads it when it is stopped, and so knows why.
fn keep(config: &Config, change: BuildChange) -> Result<(Flock<File>, BuildSettings, BuildsSaved)> {
    let decides =
        decide(config, A_MOMENT).map_err(|error| say(NotSaved::Busy, format!("{error:#}")))?;
    // What cannot be read is written anew. A build that runs was begun where it was on.
    let before = chosen(config).unwrap_or(BuildSettings {
        in_background: true,
        ..change.settings
    });
    // Also where it is off already: who wrote that can have been ended before the build was
    // stopped, and had been warned.
    let stops = !change.settings.in_background
        && fs::lock(&config.state_directory.join(RUNS), true)?.is_none();
    if stops && before.in_background && change.warning != StopWarning::Accepted {
        let text = "a build in the background runs, and would be stopped";
        return Err(say(NotSaved::BuildRuns, text));
    }
    let settings = choose(config, change.settings)?;
    if !settings.in_background && !stops {
        // The setting is saved all the same.
        gone(config).unwrap_or_else(|error| {
            let error = format!("{error:#}");
            tracing::warn!(error, "what became of the last build is not written down");
        });
    }
    Ok((decides, before, BuildsSaved { settings, stops }))
}

/// Where no build runs, one that is written down as begun was killed, or went with the power of
/// the computer. Nothing begins it again while the setting is off, so it is stopped. Only who
/// decides may ask this: no build begins meanwhile.
fn gone(config: &Config) -> Result<()> {
    let ledger = config.ledger();
    match background(&ledger)? {
        Some(build) if build.state == BuildState::Begun => {
            let (state, since) = (BuildState::Stopped, now());
            let build = BackgroundBuild {
                state,
                since,
                ..build
            };
            keep_background(&ledger, Some(&build))
        }
        _ => Ok(()),
    }
}

/// The unit that builds what is pending. It is started whenever there could be something to
/// build, asks [`may_build`] for itself, and ends at once where not.
pub const UNIT: &str = "nixos-update-build.service";

/// Begins what waits, if it may be built.
pub async fn begin_waiting(runner: &Runner) -> Result<()> {
    let started = runner.run("systemctl", &["--no-block", "start", UNIT]);
    started.await.map(drop).context("Start the build")
}

#[cfg(test)]
mod tests {
    use super::{NoBuild, Supply, Wanted, may_build};
    use update_api::building::{Battery, BuildSettings, Power, PowerWarning};

    const WARNED: Wanted = Wanted::ByHand(PowerWarning::Accepted);
    const NOT_WARNED: Wanted = Wanted::ByHand(PowerWarning::NotShown);

    fn chosen(in_background: bool, on_battery: bool) -> BuildSettings {
        BuildSettings {
            in_background,
            on_battery,
        }
    }
    fn on(power: Power, battery: Battery) -> Supply {
        Supply::new(power, battery)
    }

    #[test]
    fn a_press_on_battery_needs_the_setting_or_an_accepted_warning() {
        use Battery::{Enough, Low, Unknown};
        for in_background in [false, true] {
            let off = chosen(in_background, false);
            let allowed = chosen(in_background, true);
            for wanted in [NOT_WARNED, WARNED] {
                for battery in [Enough, Low] {
                    for setting in [off, allowed] {
                        let now = on(Power::Mains, battery);
                        assert_eq!(may_build(wanted, setting, now), Ok(()));
                    }
                }
                for power in [Power::Battery, Power::Unknown] {
                    for setting in [off, allowed] {
                        let refused = may_build(wanted, setting, on(power, Low));
                        assert_eq!(refused, Err(NoBuild::BatteryLow));
                    }
                }
            }
            // Mains power that UPower says nothing of is one of them.
            for (power, battery) in [
                (Power::Battery, Enough),
                (Power::Battery, Unknown),
                (Power::Unknown, Enough),
                (Power::Unknown, Unknown),
                (Power::Mains, Unknown),
            ] {
                {
                    let now = on(power, battery);
                    assert_eq!(may_build(NOT_WARNED, allowed, now), Ok(()));
                    let warned_first = Err(NoBuild::NotOnMains);
                    assert_eq!(may_build(NOT_WARNED, off, now), warned_first);
                    assert_eq!(may_build(WARNED, off, now), Ok(()));
                }
            }
        }
    }

    #[test]
    fn the_computer_itself_builds_only_as_it_was_chosen_and_never_on_a_low_battery() {
        let by_itself = |setting, now| may_build(Wanted::ByItself, setting, now);
        for power in [Power::Mains, Power::Battery, Power::Unknown] {
            for battery in [Battery::Enough, Battery::Low, Battery::Unknown] {
                let now = on(power, battery);
                for setting in [BuildSettings::default(), chosen(false, true)] {
                    assert_eq!(by_itself(setting, now), Err(NoBuild::NotChosen));
                }
                let expected = |on_battery: bool| match (power, battery) {
                    (Power::Mains, Battery::Enough | Battery::Low) => Ok(()),
                    (_, Battery::Low) => Err(NoBuild::BatteryLow),
                    _ if on_battery => Ok(()),
                    _ => Err(NoBuild::NotOnMains),
                };
                for on_battery in [false, true] {
                    let found = by_itself(chosen(true, on_battery), now);
                    assert_eq!(found, expected(on_battery), "{now:?}");
                }
            }
        }
    }
}

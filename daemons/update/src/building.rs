//! When something is built, and on what power.
use crate::{
    battery,
    config::Config,
    process::{CommandFailure, Runner},
};
use anyhow::{Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use update_api::building::{Battery, BuildSettings, Power, PowerWarning};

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
    let chosen = shelllist_update_store::public::builds(&config.ledger())?;
    Ok(chosen.unwrap_or_default())
}

pub fn choose(config: &Config, chosen: BuildSettings) -> Result<BuildSettings> {
    shelllist_update_store::public::choose_builds(&config.ledger(), chosen)?;
    self::chosen(config)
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

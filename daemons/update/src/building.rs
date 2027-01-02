//! When something is built, and on what power.
use crate::{
    config::Config,
    process::{CommandFailure, Runner},
};
use anyhow::Result;
use update_api::building::{BuildSettings, Power};

/// Who wants a build.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wanted {
    /// A person has pressed "Update" and confirmed it.
    ByHand,
    /// The computer itself, after a check or when mains power has come.
    ByItself,
}

/// **The one place that says when there may be a build.** Everybody who builds asks here.
#[must_use]
pub fn may_build(wanted: Wanted, chosen: BuildSettings, power: Power) -> bool {
    match wanted {
        // Who presses has chosen, and the confirmation has said that it is the battery. To
        // make that wait too, this line becomes `power != Power::Battery`.
        Wanted::ByHand => true,
        // Nobody knows the power: then it is not taken for mains power.
        Wanted::ByItself => chosen.in_background && (chosen.on_battery || power == Power::Mains),
    }
}

/// As systemd sees it, so that a computer without a battery is on mains power.
pub async fn power(runner: &Runner) -> Power {
    match runner.run::<&str>("systemd-ac-power", &[]).await {
        Ok(_) => Power::Mains,
        Err(error) => match error.downcast_ref::<CommandFailure>() {
            Some(CommandFailure { code: Some(1), .. }) => Power::Battery,
            _ => Power::Unknown,
        },
    }
}

/// What the person has chosen. Until somebody has, both are off.
pub fn chosen(config: &Config) -> Result<BuildSettings> {
    let database = database(config);
    Ok(shelllist_update_store::public::builds(&database)?.unwrap_or_default())
}

pub fn choose(config: &Config, chosen: BuildSettings) -> Result<BuildSettings> {
    shelllist_update_store::public::choose_builds(&database(config), chosen)?;
    self::chosen(config)
}

fn database(config: &Config) -> std::path::PathBuf {
    config
        .state_directory
        .join(shelllist_update_store::FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::{Wanted, may_build};
    use update_api::building::{BuildSettings, Power};

    #[test]
    fn a_press_builds_and_the_computer_itself_only_as_it_was_chosen() {
        for in_background in [false, true] {
            for on_battery in [false, true] {
                let chosen = BuildSettings {
                    in_background,
                    on_battery,
                };
                for power in [Power::Mains, Power::Battery, Power::Unknown] {
                    assert!(may_build(Wanted::ByHand, chosen, power));
                    let expected = in_background && (on_battery || power == Power::Mains);
                    let builds = may_build(Wanted::ByItself, chosen, power);
                    assert_eq!(builds, expected, "{chosen:?} {power:?}");
                }
            }
        }
        let nobody_chose = BuildSettings::default();
        assert!(!may_build(Wanted::ByItself, nobody_chose, Power::Mains));
    }
}

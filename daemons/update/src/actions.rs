//! What a person may ask root to do, on `/run/nixos-update-actions.sock`.
//!
//! The group `wheel` may open the socket, and only the one whose system it is may ask for
//! anything, and root: see [`may_ask`]. What the caller has seen counts for nothing:
//! everything is looked at again here, and once more by the unit that is started.
//!
//! Root cannot tell a press that a person has confirmed from a bare call by any program that
//! the same person runs. The confirmation is against a slip of the hand and protects from no
//! program: that is what "one confirmation, no password" means.
use crate::{
    building::{self, NoBuild, Wanted, may_build},
    config::Config,
    connection::{Door, limits, may_ask, told_to_end},
    pending,
    process::{Interruption, Runner},
    update,
};
use anyhow::{Context, Result};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Refused, Rule, Unknown},
};
use shelllist_daemon_tokio::frames::{Asker, refusal, refuse, say, serve_connection};
use std::sync::Arc;
use tokio::net::UnixStream;
use update_api::{
    UpdateActions,
    actions::{self, Handler},
    building::{BuildSettings, PowerWarning},
    params::Action,
    pending::valid_plan,
    refusals::{NotStarted, WhyNot},
};

/// The units that an action starts. An update has a unit for each plan.
const CHECK_SYSTEM: &str = "nixos-update-check-all.service";
const CHECK_AI_TOOLS: &str = "nixos-ai-tools-check.service";
const CHECK_APPLICATIONS: &str = "nixos-update-application-releases.service";
const CHECK_PACKAGES: &str = "nixos-package-availability.service";
const RECOVER: &str = "nixos-update-recover.service";
const UPDATE: &str = "nixos-update-apply@";

/// Answers the connection that systemd accepted. No property of a unit and no mode of a job
/// travels over it.
pub async fn serve(config: &Config, runner: &Runner, stream: UnixStream) -> Result<()> {
    let door = Door::Changes;
    let service = Arc::new(Service {
        allowed: may_ask(config, door, &stream)?,
        config: config.clone(),
        runner: runner.clone(),
    });
    serve_connection(stream, service, limits(door), told_to_end(runner)).await
}

struct Service {
    config: Config,
    runner: Runner,
    allowed: bool,
}

shelllist_daemon_tokio::serve_tables! {
    service: Service;
    daemon: UpdateActions;
    tables: [actions];
}

impl Handler for Service {
    type Caller = Asker;

    async fn begin(&self, action: Action, _: Asker) -> Answer<(), NotStarted> {
        if !self.allowed {
            return Err(Refused::Said(NotStarted::NotYours));
        }
        let begun = begin(&self.config, &self.runner, &action).await;
        begun.map_err(refusal)
    }
}

/// Looks at everything again, and starts the unit.
pub async fn begin(config: &Config, runner: &Runner, action: &Action) -> Result<()> {
    let unit = match action {
        Action::CheckSystem => CHECK_SYSTEM.into(),
        Action::CheckAiTools => CHECK_AI_TOOLS.into(),
        Action::CheckApplications => CHECK_APPLICATIONS.into(),
        Action::CheckPackages => CHECK_PACKAGES.into(),
        Action::Recover => {
            idle(config)?;
            // The unit takes both locks again; this only answers promptly.
            let pending = update::recovery_pending(config).map_err(|error| {
                let why = NotStarted::Blocked(WhyNot::NeedsRecovery);
                say(why, format!("{error:#}"))
            })?;
            if !pending {
                let text = "No interrupted deployment needs recovery";
                return Err(say(NotStarted::NothingToRecover, text));
            }
            RECOVER.into()
        }
        Action::Update { plan, warning } => {
            offered(config, plan)?;
            powered(config, runner, *warning).await?;
            format!("{UPDATE}{plan}.service")
        }
        Action::Reboot => return update::reboot(config, runner).await,
    };
    runner
        .run(
            "systemctl",
            &["--no-block", "--job-mode=fail", "start", &unit],
        )
        .await
        .with_context(|| format!("Start {unit}"))
        .map_err(|error| {
            tracing::warn!(error = format!("{error:#}"), "a unit was not started");
            not_taken(&error)
        })?;
    Ok(())
}

/// The system did not take it. Where we were told to end in the middle of asking, it may have
/// taken it all the same.
pub(crate) fn not_taken(error: &anyhow::Error) -> anyhow::Error {
    let text = format!("{error:#}");
    if error.is::<Interruption>() {
        return refuse(Refused::<NotStarted>::Unknown(Unknown::Unconfirmed), text);
    }
    say(NotStarted::NotTaken, text)
}

/// No rebuild and no update holds the lock now.
fn idle(config: &Config) -> Result<()> {
    let held = crate::fs::lock(&config.deployment_lock, false)?;
    held.map(drop).ok_or_else(|| {
        let text = "A rebuild or update is already running";
        say(NotStarted::Running, text)
    })
}

/// The plan is what an update would do now.
fn offered(config: &Config, plan: &str) -> Result<()> {
    if !valid_plan(plan) {
        let (field, rule) = (field_name!("plan"), Rule::Form);
        return Err(refuse(
            Refused::<NotStarted>::Invalid { field, rule },
            "a plan has 16 hexadecimal digits",
        ));
    }
    idle(config)?;
    update::refusal(config).map_err(|it| say(NotStarted::Blocked(it.why), it.text))?;
    let previous = pending::load(config).ok().flatten();
    let set = pending::compute(config, crate::job::now(), previous.as_ref());
    let attempt = update::last_attempt(config);
    let plans = update::plans(&set, attempt.as_ref());
    if !plans.iter().any(|it| it.id == plan) {
        let text = "The pending updates changed since they were shown; refresh and try again";
        return Err(say(NotStarted::Changed, text));
    }
    Ok(())
}

/// The computer may build now. What it runs on is looked at here, and not taken from the
/// caller. The unit does not ask again: the press has been answered by then.
async fn powered(config: &Config, runner: &Runner, warning: PowerWarning) -> Result<()> {
    // A setting that cannot be read is off: then the person is asked once more than needed.
    let chosen = building::chosen(config).unwrap_or_else(|error| {
        let error = format!("{error:#}");
        tracing::warn!(
            error,
            "whether to build on battery cannot be read, so it is off"
        );
        BuildSettings::default()
    });
    let (supply, silent) = building::supply(config, runner).await;
    building::tell(silent.as_ref());
    may_build(Wanted::ByHand(warning), chosen, supply).map_err(|why| match why {
        NoBuild::BatteryLow => say(NotStarted::BatteryLow, "the battery is low"),
        // That the computer does not build by itself never comes after a press.
        NoBuild::NotOnMains | NoBuild::NotChosen => {
            let power = supply.power();
            let text = "the computer is not on mains power";
            say(NotStarted::NotOnMains { power }, text)
        }
    })
}

/// What the modules of the system have to say, so that an action starts what it names.
#[cfg(test)]
mod modules {
    use super::{
        CHECK_AI_TOOLS, CHECK_APPLICATIONS, CHECK_PACKAGES, CHECK_SYSTEM, RECOVER, UPDATE,
    };

    const SESSION: &str = include_str!("../nix/session-module.nix");
    const SYSTEM: &str = include_str!("../nix/system-updates.nix");
    const TOOLS: &str = include_str!("../nix/tool-updates.nix");

    #[test]
    fn the_socket_is_for_wheel_and_every_unit_that_an_action_starts_is_installed() {
        for line in [
            "ListenStream = \"/run/nixos-update-actions.sock\"",
            "SocketGroup = \"wheel\"",
            "SocketMode = \"0660\"",
            "update-worker action-service",
        ] {
            assert!(SESSION.contains(line), "{line}");
        }
        assert!(!SESSION.contains("org.freedesktop.systemd1.manage-units"));
        // Root reads its ledger itself, and no reading goes without this file. Where a unit
        // keeps everything else from being written, it has to be named. The third program of
        // root has the whole folder.
        let ledger =
            "ReadWritePaths = [ \"-/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db-tshm\" ];";
        for (module, unit, needs) in [
            (SESSION, "\"nixos-update-actions@\" =", ledger),
            (SYSTEM, "\"nixos-update-observations@\" =", ledger),
            (
                SYSTEM,
                "\"nixos-package-policy@\" =",
                "StateDirectory = [ \"nixos-delayed-updates-v2\" \"nixos-ai-tools\" ];",
            ),
        ] {
            let (_, unit_on) = module.split_once(unit).unwrap();
            let (settings, _) = unit_on.split_once("\n      };").unwrap();
            assert!(settings.contains("ProtectSystem = \"strict\";"), "{unit}");
            assert!(settings.contains(needs), "{unit} cannot read the ledger");
        }
        for unit in [
            CHECK_SYSTEM,
            CHECK_AI_TOOLS,
            CHECK_APPLICATIONS,
            CHECK_PACKAGES,
            RECOVER,
        ] {
            let name = unit.strip_suffix(".service").unwrap();
            let installed = format!("{name} =");
            assert!(
                SYSTEM.contains(&installed) || TOOLS.contains(&installed),
                "{unit}"
            );
        }
        assert!(SYSTEM.contains(&format!("\"{UPDATE}\" =")));
        assert!(SYSTEM.contains("update-worker update %i"));
        assert!(SYSTEM.contains("update-worker recover\""));
        // The switch must never stop or restart the unit that performs it.
        assert!(SYSTEM.contains("restartIfChanged = false"));
    }

    /// An end without a failure stays an end. After one with a failure the unit never gives
    /// up, and waits longer each time. Nothing but the session starts it.
    #[test]
    fn the_session_daemon_is_started_again_for_as_long_as_it_takes() {
        let (_, daemon) = SESSION
            .split_once("systemd.user.services.update-daemon = {")
            .unwrap();
        let says = |name| -> Vec<_> {
            let lines = daemon.lines().map(str::trim);
            lines.filter(|line| line.starts_with(name)).collect()
        };
        assert_eq!(
            says("unitConfig.StartLimit"),
            ["unitConfig.StartLimitIntervalSec = 0;"]
        );
        assert_eq!(
            says("Restart"),
            [
                "Restart = \"on-failure\";",
                "RestartSec = 2;",
                "RestartSteps = 4;",
                "RestartMaxDelaySec = 30;"
            ]
        );
        assert_eq!(
            says("ExecStart"),
            ["ExecStart = \"${cfg.package}/bin/update-daemon daemon\";"]
        );
        assert!(!SESSION.contains("dbus") && !SESSION.contains("BusName"));
    }

    #[test]
    fn the_only_timer_checks_and_builds_nothing() {
        assert!(
            !TOOLS.contains("systemd.timers") && !TOOLS.contains("systemdLib.timer"),
            "AI tools have no timer"
        );
        assert!(!SESSION.contains("timer"));
        let timers: Vec<_> = SYSTEM
            .lines()
            .filter_map(|line| line.trim().strip_prefix("timers."))
            .collect();
        assert_eq!(timers.len(), 1, "{timers:?}");
        assert!(timers[0].starts_with("nixos-update-check ="));
        assert_eq!(SYSTEM.matches("systemdLib.timer").count(), 1);
        for removed in [
            "run-delayed",
            "catch-up-delayed",
            "check-delayed",
            "apply-delayed",
            "OnUnitActiveSec",
        ] {
            assert!(!SYSTEM.contains(removed), "{removed}");
        }
        // The timer's unit checks first, then only observes.
        assert!(SYSTEM.contains("update-worker check-all"));
        assert!(
            SYSTEM.contains("nixos-update-check = checkService") && SYSTEM.contains("\" daily\"")
        );
        assert!(!SYSTEM.contains("bin/ai-tools update") && !SYSTEM.contains("build-pending"));
    }

    /// The unit is always there and asks for itself whether it may: no configuration decides it.
    #[test]
    fn a_check_and_mains_power_start_the_build_and_the_worker_decides() {
        for line in [
            "onSuccess = [ \"nixos-update-build.service\" ];",
            "onFailure = [ \"nixos-update-build.service\" ];",
            "systemd.services.nixos-update-check = thenBuild;",
            "systemd.services.nixos-update-check-all = thenBuild;",
            "systemd.services.nixos-package-availability = thenBuild;",
            "SUBSYSTEM==\"power_supply\", ATTR{online}==\"1\"",
            // It cannot begin on mains power without an answer of UPower.
            "services.upower.enable = lib.mkDefault true;",
            "systemd.services.upower = lib.mkIf config.services.upower.enable {",
        ] {
            assert_eq!(SESSION.matches(line).count(), 1, "{line}");
        }
        // That of mains power, and that of UPower when it has started.
        let starts = "systemctl start --no-block nixos-update-build.service";
        assert_eq!(SESSION.matches(starts).count(), 2);
        // What can change what is pending for a build, and nothing else.
        assert_eq!(SESSION.matches("= thenBuild;").count(), 3);
        let unit = crate::building::UNIT.strip_suffix(".service").unwrap();
        assert!(SESSION.contains(&format!("systemd.services.{unit} =")));
        assert_eq!(SESSION.matches("update-worker build-pending").count(), 1);
        assert!(!SESSION.contains("ConditionACPower"));
    }
}

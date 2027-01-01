//! What a person may ask root to do, on `/run/nixos-update-actions.sock`.
//!
//! The group `wheel` may open the socket, and nobody else. What the caller has seen counts for
//! nothing: everything is looked at again here, and once more by the unit that is started.
use crate::{config::Config, pending, process::Runner, update};
use anyhow::{Context, Result};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, refusal, refuse, say, serve_connection};
use std::sync::Arc;
use tokio::net::UnixStream;
use update_api::{
    UpdateActions,
    actions::{self, Handler},
    params::Action,
    pending::valid_plan,
    refusals::NotStarted,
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
    let service = Arc::new(Service {
        config: config.clone(),
        runner: runner.clone(),
    });
    let never = std::future::pending();
    serve_connection(stream, service, FrameLimits::default(), never).await
}

struct Service {
    config: Config,
    runner: Runner,
}

shelllist_daemon_tokio::serve_tables! {
    service: Service;
    daemon: UpdateActions;
    tables: [actions];
}

impl Handler for Service {
    type Caller = Asker;

    async fn begin(&self, action: Action, _: Asker) -> Answer<(), NotStarted> {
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
            if !update::recovery_pending(config) {
                let text = "No interrupted deployment needs recovery";
                return Err(say(NotStarted::NothingToRecover, text));
            }
            RECOVER.into()
        }
        Action::Update { plan } => {
            offered(config, plan)?;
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
            say(NotStarted::NotTaken, format!("{error:#}"))
        })?;
    Ok(())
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

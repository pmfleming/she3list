//! Independent vendor updates: no Git, host flake, or local project dependency.
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "the vendors answer in JSON"
)]
pub mod discovery;
pub mod failure;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "nix takes the inputs of a recipe as JSON, and its fingerprint is of them"
)]
mod model;
#[expect(
    clippy::disallowed_macros,
    clippy::disallowed_methods,
    clippy::disallowed_types,
    reason = "nix reads the release as JSON, and the state of a tool is JSON until \"state into the store\""
)]
pub mod profiles;
pub use model::{
    Asset, Comparison, Hold, Operation, Release, Tool, ToolPhase, ToolState, VendorConfig, Version,
    command, parse_tool,
};

use crate::{
    config::Config,
    fs::{lock, private_directory, read_json, remove, write_json},
    job::{Outcome, Phase, Status, now},
    process::{Interruption, Runner},
};
use anyhow::{Context, Result, ensure};
use discovery::Metadata;
use profiles::Profiles;
use std::{collections::BTreeMap, os::unix::fs::FileTypeExt};

async fn update(
    profiles: &Profiles<'_>,
    client: &impl Metadata,
    tool: Tool,
    check_only: bool,
    target: Option<&str>,
) -> Result<bool> {
    profiles.initialize(tool)?;
    let Some(_held) = lock(&profiles.directory(tool).join("update.lock"), true)? else {
        return Ok(false);
    };
    if !check_only {
        profiles.prune(tool)?;
    }
    let mut state = profiles.status(tool)?;
    state.phase = ToolPhase::Checking;
    state.last_attempt = Some(now());
    state.error = None;
    profiles.save(&state)?;
    let result = update_inner(profiles, client, &mut state, check_only, target).await;
    let success = match result {
        Ok(success) => success,
        Err(error) => {
            eprintln!("{tool}: {error:#}");
            state.fail(error);
            false
        }
    };
    // Every early return, including held/check-only/current, finalizes status.
    state.finished_at = Some(now());
    profiles.save(&state)?;
    Ok(success)
}
async fn update_inner(
    profiles: &Profiles<'_>,
    client: &impl Metadata,
    state: &mut ToolState,
    check_only: bool,
    target: Option<&str>,
) -> Result<bool> {
    let tool = state.tool;
    if target.is_none() {
        observe(profiles, client, state).await?;
    }
    if pinned(profiles, state)? {
        // An intentional pin satisfies policy; it is not a failed update.
        state.phase = ToolPhase::Current;
        state.error = None;
        return Ok(true);
    }
    if state.hold.is_some() {
        state.phase = ToolPhase::Held;
        state.error = Some(format!(
            "Updates paused after rollback; use ai-tools resume {tool}"
        ));
        return Ok(check_only);
    }
    let release = state
        .latest_release
        .as_ref()
        .context("missing discovered release")?;
    if let Some(installed) = &state.installed_version {
        ensure!(
            release.version.parse::<Version>()? >= installed.parse()?,
            "vendor latest moved backwards; refusing an automatic downgrade"
        );
    }
    let current = profiles.installed(tool)?.as_ref() == Some(release);
    let fingerprint = release.fingerprint(&profiles.config.vendor)?;
    ensure!(
        target.is_none_or(|expected| expected == fingerprint),
        "{tool}: the observed release changed; refresh and try again"
    );
    let current = current && profiles.current_fingerprint(tool)?.as_deref() == Some(&fingerprint);
    if target.is_none()
        && let Some(error) = suppressed(state.build_failure.as_ref(), &fingerprint, check_only)
    {
        state.phase = ToolPhase::Failed;
        state.error = Some(error);
        return Ok(false);
    }
    if current || check_only {
        state.phase = if current {
            ToolPhase::Current
        } else {
            ToolPhase::Available
        };
        return Ok(true);
    }
    state.phase = ToolPhase::Building;
    profiles.save(state)?;
    let built = profiles.build(release, &fingerprint).await;
    // Cancellation is not evidence that these immutable inputs are bad.
    if let Err(error) = &built
        && !profiles
            .runner
            .cancelled
            .load(std::sync::atomic::Ordering::SeqCst)
        && error.downcast_ref::<Interruption>() != Some(&Interruption::Cancelled)
    {
        state.build_failure = Some(failure::BuildFailure::record(
            state.build_failure.as_ref(),
            fingerprint,
            error,
            now(),
        ));
    }
    let profile = built?;
    state.build_failure = None;
    profiles.runner.check_cancelled()?;
    profiles.activate(tool, &profile)?;
    state.phase = ToolPhase::Activated;
    state.last_activation = Some(now());
    Ok(true)
}
/// Record the provider's latest release and when it was first seen.
async fn observe(
    profiles: &Profiles<'_>,
    client: &impl Metadata,
    state: &mut ToolState,
) -> Result<()> {
    let release = discovery::discover(client, state.tool).await?;
    if state.latest_version.as_deref() != Some(&release.version) {
        state.latest_first_seen = Some(now());
    } else if state.latest_first_seen.is_none() {
        state.latest_first_seen = state.last_successful_check.or_else(|| Some(now()));
    }
    state.latest_version = Some(release.version.clone());
    state.latest_release = Some(release);
    state.last_successful_check = Some(now());
    profiles.save(state)
}
/// Whether an intentional policy pin governs the tool; the pinned release
/// must be the installed one.
fn pinned(profiles: &Profiles<'_>, state: &ToolState) -> Result<bool> {
    let Some(package) = profiles
        .config
        .package_registry
        .packages
        .iter()
        .find(|p| crate::policy_service::tool(&p.policy.package) == Some(state.tool))
    else {
        return Ok(false);
    };
    let Some(pin) = crate::package_plan::policies(profiles.config)?
        .1
        .into_iter()
        .find(|p| p.package == package.policy.package)
        .and_then(|policy| policy.pin)
    else {
        return Ok(false);
    };
    ensure!(
        state
            .installed_version
            .as_deref()
            .is_some_and(|v| crate::fs::hash(v.as_bytes()) == pin),
        "pinned AI release is not installed"
    );
    Ok(true)
}
/// The error shown instead of rebuilding a release whose build already failed.
fn suppressed(
    failure: Option<&failure::BuildFailure>,
    fingerprint: &str,
    check_only: bool,
) -> Option<String> {
    let failure = failure.filter(|f| {
        f.fingerprint == fingerprint && (check_only || f.blocked(fingerprint, now()))
    })?;
    let retry = failure
        .retry_at
        .map_or("unchanged failed inputs".into(), |at| {
            format!("retry after {at}")
        });
    Some(format!(
        "{}\nBuild suppressed: {retry}. Use Update to try again.",
        failure.error
    ))
}

fn incident_keys(states: &[ToolState]) -> Vec<String> {
    states.iter().filter_map(ToolState::incident).collect()
}
#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct NotificationState {
    at: Option<u64>,
    incidents: Vec<String>,
}
impl NotificationState {
    fn reconcile(&mut self, active: &[String], now: u64, interval: u64) -> bool {
        self.incidents.retain(|key| active.contains(key));
        let fresh = active.iter().any(|key| !self.incidents.contains(key));
        // Retain the last successful delivery time even while recovering or
        // throttled. Pending incidents are acknowledged only after delivery.
        fresh && self.at.is_none_or(|at| now.saturating_sub(at) >= interval)
    }
    fn delivered(&mut self, active: Vec<String>, now: u64) {
        self.at = Some(now);
        self.incidents = active;
    }
}
async fn notify(profiles: &Profiles<'_>, message: Option<&str>) -> Result<()> {
    let marker = profiles.root().join("last-notification.json");
    let mut last: NotificationState = read_json(&marker)?.unwrap_or_default();
    let active = incident_keys(&reports(profiles.config));
    let due = last.reconcile(&active, now(), profiles.config.notify_interval);
    private_directory(&profiles.config.ai_state_directory)?;
    private_directory(&profiles.root())?;
    // Clear recovered incidents even without a desktop session. Never acknowledge
    // a new incident until delivery succeeds.
    write_json(&marker, &last, 0o644)?;
    if !due || message.is_none() {
        return Ok(());
    }
    let message = message.unwrap_or_default();
    let user = profiles.config.user()?;
    let bus = std::path::PathBuf::from(format!("/run/user/{}/bus", user.uid));
    if !std::fs::metadata(&bus).is_ok_and(|m| m.file_type().is_socket()) {
        return Ok(());
    }
    let mut runner = profiles.runner.clone();
    runner.timeout = std::time::Duration::from_secs(15);
    runner
        .run(
            "runuser",
            &[
                "-u",
                &profiles.config.username,
                "--",
                "env",
                &format!("DBUS_SESSION_BUS_ADDRESS=unix:path={}", bus.display()),
                "notify-send",
                "--urgency=critical",
                "--app-name=nixos-ai-tools",
                "AI tool updates need attention",
                &message.chars().take(1500).collect::<String>(),
            ],
        )
        .await?;
    last.delivered(active, now());
    write_json(&marker, &last, 0o644)
}
/// The caller holds the AI family lock. Per-tool outcomes never mutate shared
/// status from concurrent futures; ordinary failures do not cancel other tools.
pub async fn batch(
    config: &Config,
    runner: &Runner,
    status: &mut Status,
    operation: &Operation,
    client: Option<&impl Metadata>,
) -> Result<Outcome> {
    ensure!(
        matches!(
            operation,
            Operation::Update(..) | Operation::Apply(_) | Operation::Stale
        ),
        "not a vendor batch operation"
    );
    let profiles = Profiles { config, runner };
    let before = reports(config);
    status.phase(Phase::Checking)?;
    let (targets, check_only) = match operation {
        Operation::Update(tools, check_only) => (
            tools.iter().map(|&tool| (tool, None)).collect::<Vec<_>>(),
            *check_only,
        ),
        Operation::Apply(tools) => (
            tools
                .iter()
                .map(|(&tool, target)| (tool, Some(target.as_str())))
                .collect(),
            false,
        ),
        _ => (Vec::new(), false),
    };
    let results = if !targets.is_empty() {
        let client = client.context("missing metadata client")?;
        futures_util::future::join_all(targets.iter().map(|&(tool, target)| {
            let profiles = &profiles;
            async move {
                (
                    tool,
                    update(profiles, client, tool, check_only, target).await,
                )
            }
        }))
        .await
        .into_iter()
        .collect::<BTreeMap<_, _>>()
    } else {
        BTreeMap::new()
    };
    let mut states = reports(config);
    for state in &mut states {
        if let Some(Err(error)) = results.get(&state.tool) {
            state.fail(error);
        }
    }
    let succeeded = results.values().all(|result| matches!(result, Ok(true)));
    let (phase, outcome) = if matches!(operation, Operation::Apply(_)) {
        let selected = states
            .iter()
            .filter(|state| results.contains_key(&state.tool))
            .cloned()
            .collect::<Vec<_>>();
        summarize(&selected, succeeded, false)
    } else {
        summarize(&states, succeeded, matches!(operation, Operation::Stale))
    };
    let mutating = matches!(operation, Operation::Update(_, false) | Operation::Apply(_));
    // Both reports enumerate Tool::ALL in order, including unreadable tool state.
    status.components = states
        .into_iter()
        .zip(before)
        .map(|(state, old)| {
            let attempted = mutating && results.contains_key(&state.tool);
            component(state, old, attempted)
        })
        .collect();
    status.phase(phase)?;
    if config.notification_owner == shelllist_update_status::NotificationOwner::Legacy
        && let Err(notification) = notify(&profiles, outcome.error.as_deref()).await
    {
        eprintln!("Desktop notification unavailable: {notification:#}");
    }
    Ok(outcome)
}

/// One tool's public result; only an attempted activation can change it.
fn component(
    state: ToolState,
    old: ToolState,
    attempted: bool,
) -> shelllist_update_status::ComponentResult {
    let changed = attempted
        && state.phase == ToolPhase::Activated
        && (old.installed_version != state.installed_version
            || old.profile != state.profile
            || old.last_activation != state.last_activation);
    shelllist_update_status::ComponentResult {
        name: state.tool.to_string(),
        changed,
        phase: state.phase.as_str().into(),
        error: state
            .problem()
            .map(|message| message.chars().take(1200).collect()),
        incident: state.incident(),
        before: old.installed_version,
        after: state.installed_version,
    }
}

fn summarize(states: &[ToolState], succeeded: bool, stale: bool) -> (Phase, Outcome) {
    let mut problems: Vec<_> = states.iter().filter_map(ToolState::problem).collect();
    if !succeeded && problems.is_empty() {
        problems.push("A tool is busy; retry after its current operation finishes".into());
    }
    // First matching row wins; availability outranks a previous activation.
    let phase = [
        (
            !problems.is_empty(),
            if stale { Phase::Stale } else { Phase::Blocked },
        ),
        (
            states.iter().any(|s| s.phase == ToolPhase::Available),
            Phase::Available,
        ),
        (
            states.iter().any(|s| s.phase == ToolPhase::Activated),
            Phase::Activated,
        ),
    ]
    .into_iter()
    .find(|(applies, _)| *applies)
    .map_or(Phase::Current, |(_, phase)| phase);
    let error =
        (!problems.is_empty()).then(|| problems.join("; ").chars().take(6000).collect::<String>());
    (
        phase,
        Outcome {
            exit_code: i32::from(!succeeded),
            status_code: i32::from(!stale && error.is_some()),
            error,
        },
    )
}
pub fn control(config: &Config, operation: &Operation) -> Result<()> {
    let runner = config.runner();
    let profiles = Profiles {
        config,
        runner: &runner,
    };
    let (tool, rollback) = match operation {
        Operation::Rollback(tool) => (*tool, true),
        Operation::Resume(tool) | Operation::Retry(tool) => (*tool, false),
        _ => anyhow::bail!("not a tool control operation"),
    };
    profiles.initialize(tool)?;
    let _held = lock(&profiles.directory(tool).join("update.lock"), true)?
        .context("tool update is busy")?;
    if matches!(operation, Operation::Retry(_)) {
        let mut state = profiles.status(tool)?;
        ensure!(
            state.hold.is_none(),
            "{tool} is held after rollback; use resume first"
        );
        state.build_failure = None;
        profiles.save(&state)
    } else if rollback {
        profiles.rollback(tool)
    } else {
        remove(&profiles.directory(tool).join("hold.json"))
    }
}
pub fn reports(config: &Config) -> Vec<ToolState> {
    let runner = config.runner();
    let profiles = Profiles {
        config,
        runner: &runner,
    };
    Tool::ALL
        .into_iter()
        .map(|tool| profiles.report(tool))
        .collect()
}
/// The same, as others are told.
pub fn tool_reports(config: &Config) -> Vec<update_api::software::ToolReport> {
    reports(config).into_iter().map(ToolState::report).collect()
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "the state of a tool is JSON until \"state into the store\""
)]
mod notification_tests {
    use super::{NotificationState, Tool, ToolPhase, ToolState, incident_keys};
    #[test]
    fn phase_wire_names_and_failure_keys_preserve_identity() -> serde_json::Result<()> {
        for phase in [
            ToolPhase::NeverChecked,
            ToolPhase::Checking,
            ToolPhase::Building,
            ToolPhase::Available,
            ToolPhase::Current,
            ToolPhase::Activated,
            ToolPhase::Held,
            ToolPhase::Failed,
        ] {
            assert_eq!(serde_json::to_value(phase)?, phase.as_str());
            assert_eq!(
                serde_json::from_value::<ToolPhase>(phase.as_str().into())?,
                phase
            );
        }
        let mut state = ToolState::empty(Tool::T3);
        state.fail("command nix-build exited with status 1\n/tmp/first: timing 1ms");
        let first = incident_keys(std::slice::from_ref(&state));
        state.fail("command nix-build exited with status 1\n/tmp/second: timing 9ms");
        assert_eq!(incident_keys(std::slice::from_ref(&state)), first);
        state.fail("release metadata is invalid\nnew details");
        assert_ne!(incident_keys(&[state]), first);
        Ok(())
    }
    #[test]
    fn throttling_preserves_delivery_time_and_never_acknowledges_pending_incidents() {
        let first = vec!["t3:failure:first".into()];
        let next = vec!["pi:failure:second".into()];
        let mut state = NotificationState::default();
        assert!(state.reconcile(&first, 100, 60));
        // No session or failed delivery: the next run must still attempt it.
        assert!(state.reconcile(&first, 101, 60));
        assert!(state.at.is_none() && state.incidents.is_empty());
        state.delivered(first.clone(), 101);
        assert!(!state.reconcile(&first, 500, 60));
        assert!(!state.reconcile(&next, 120, 60));
        assert_eq!(state.at, Some(101));
        assert!(state.incidents.is_empty());
        // Persist/reload while throttled; the deadline must survive that write.
        let mut state: NotificationState =
            serde_json::from_slice(&serde_json::to_vec(&state).unwrap()).unwrap();
        assert!(!state.reconcile(&next, 160, 60));
        assert!(state.reconcile(&next, 161, 60));
        state.delivered(next.clone(), 161);
        assert!(!state.reconcile(&[], 170, 60));
        assert!(state.incidents.is_empty());
        assert!(!state.reconcile(&next, 180, 60));
        assert!(state.reconcile(&next, 221, 60));
        // Partial recovery preserves delivered keys; a new component stays
        // pending through throttling and a recurrence must alert again.
        state.delivered(first.clone(), 221);
        let both = vec![first[0].clone(), next[0].clone()];
        for (active, at, due, retained) in [(&both, 222, false, &first), (&both, 281, true, &first)]
        {
            assert_eq!(state.reconcile(active, at, 60), due);
            assert_eq!(&state.incidents, retained);
        }
        state.delivered(both, 281);
        assert!(!state.reconcile(&first, 282, 60));
        assert_eq!(state.incidents, first);
        assert!(!state.reconcile(&[], 283, 60));
        assert!(!state.reconcile(&first, 284, 60));
        assert!(state.reconcile(&first, 341, 60));
        let mut legacy: NotificationState = serde_json::from_str(r#"{"at":10}"#).unwrap();
        assert!(!legacy.reconcile(&first, 20, 60));
        assert!(legacy.reconcile(&first, 70, 60));
    }
}

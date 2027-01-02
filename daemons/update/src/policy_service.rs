//! What the person decides: which release of a package is chosen, and when the computer builds
//! by itself. Only whose system it is may change that, and root.
use crate::{
    application_releases::inventory,
    availability::Ledger,
    config::Config,
    connection::{Door, limits, may_ask, told_to_end},
    fs,
    package_plan::{Policies, effective_policies, validate_policy},
    policy::Policy,
    process::Runner,
    vendor::{Tool, profiles::Profiles},
};
use anyhow::{Context, Result};
use shelllist_daemon_core::{
    field_name,
    socket::{Answer, Refused, Rule},
};
use shelllist_daemon_tokio::frames::{Asker, refusal, refuse, say, serve_connection};
use std::{path::Path, sync::Arc};
use tokio::net::UnixStream;
use update_api::{
    UpdatePolicy,
    building::{BuildChange, BuildsSaved},
    params::{Pin, PolicyChange, PolicyParams},
    policy::{self, Handler},
    refusals::{NoPolicy, NotSaved},
    software::{Choice, PackagePolicy},
};

const MOST_NAME: u32 = 256;

pub fn tool(package: &str) -> Option<Tool> {
    match package {
        "claude-code" => Some(Tool::Claude),
        "codex" => Some(Tool::Codex),
        "antigravity-cli" => Some(Tool::Antigravity),
        "pi-coding-agent" => Some(Tool::Pi),
        "t3code" => Some(Tool::T3),
        _ => None,
    }
}

/// The package declared by an installed store path in the active system.
fn installed_package(config: &Config, store_path: &str) -> Result<String> {
    let packages = inventory::recorded(&config.active_system);
    let found = packages
        .into_iter()
        .flatten()
        .find(|package| package.store_path.as_deref() == Some(store_path));
    let package = found.ok_or_else(|| {
        let text = "installation is no longer declared";
        say(NoPolicy::NotInstalled, text)
    })?;
    Ok(package.package_id.unwrap_or(package.name))
}

/// Newest first, one entry per version, keeping a pinned release visible.
fn choices(ledger: &Ledger, policy: &Policy) -> Vec<Choice> {
    let mut candidates: Vec<_> = ledger
        .candidates
        .iter()
        .filter(|c| c.package == policy.package && c.source == policy.source)
        .collect();
    candidates.sort_by_key(|c| std::cmp::Reverse(c.sequence));
    let mut seen = std::collections::BTreeSet::new();
    candidates
        .into_iter()
        .filter(|c| seen.insert(&c.version) || policy.pin.as_ref() == Some(&c.release))
        .take(100)
        .map(|c| Choice {
            release: c.release.clone(),
            version: c.version.clone(),
        })
        .collect()
}

/// `None`: nobody configured this package.
pub fn view(config: &Config, params: &PolicyParams) -> Result<Option<PackagePolicy>> {
    if params.package.len() > MOST_NAME as usize {
        let (least, most) = (0, MOST_NAME);
        let (field, rule) = (field_name!("package"), Rule::Length { least, most });
        return Err(refuse(
            Refused::<NoPolicy>::Invalid { field, rule },
            "the name of the package is too long",
        ));
    }
    match &params.store_path {
        Some(path) => shown(config, &installed_package(config, path)?),
        None => shown(config, &params.package),
    }
}
fn shown(config: &Config, id: &str) -> Result<Option<PackagePolicy>> {
    let state = Policies::load(config)?;
    let Some(policy) = effective_policies(config, &state)?
        .into_iter()
        .find(|p| p.package == id)
    else {
        return Ok(None);
    };
    let ledger = Ledger::load(&config.packages_directory())?;
    let tool = tool(id).and_then(|tool| {
        let mut reports = crate::vendor::tool_reports(config).into_iter();
        reports.find(|report| report.tool == tool)
    });
    let entry = config
        .package_registry
        .packages
        .iter()
        .find(|p| p.policy.package == id);
    let sources = config
        .package_registry
        .sources
        .keys()
        .filter(|source| entry.is_some_and(|entry| entry.allows(source)))
        .cloned()
        .collect();
    Ok(Some(PackagePolicy {
        revision: state.revision,
        choices: choices(&ledger, &policy),
        policy,
        sources,
        tool,
    }))
}

/// Hold the tool's update lock; AI pins select only the installed release.
fn pin_vendor(
    profiles: &Profiles,
    tool: Tool,
    original: &Policy,
    source: &str,
    pin: Option<&Pin>,
) -> Result<(nix::fcntl::Flock<std::fs::File>, Option<String>)> {
    profiles.initialize(tool)?;
    let lock = fs::lock(&profiles.directory(tool).join("update.lock"), true)?.ok_or_else(|| {
        let text = "AI update in progress; retry after it completes";
        say(NotSaved::Busy, text)
    })?;
    if source != original.source {
        let text = "AI source is owned by its configured provider";
        return Err(say(NotSaved::SourceNotAllowed, text));
    }
    let Some(pin) = pin else {
        return Ok((lock, None));
    };
    let installed = profiles.installed(tool)?.ok_or_else(|| {
        let text = "no independently installed version to pin";
        say(NotSaved::NothingInstalled, text)
    })?;
    let installed = fs::hash(installed.version.as_bytes());
    if matches!(pin, Pin::Release(release) if *release != installed) {
        let text = "AI pins currently select the installed provider version";
        return Err(say(NotSaved::NoSuchRelease, text));
    }
    Ok((lock, Some(installed)))
}

fn pin_recorded(directory: &Path, policy: &Policy, pin: Option<&Pin>) -> Result<Option<String>> {
    let Some(pin) = pin else {
        return Ok(None);
    };
    let ledger = Ledger::load(directory)?;
    let recorded = match pin {
        Pin::Release(pin) => ledger
            .candidates
            .iter()
            .any(|c| c.matches(policy) && &c.release == pin)
            .then(|| pin.clone()),
        // Only an AI tool knows what is installed.
        Pin::Installed => None,
    };
    let text = "pin has no recorded package source";
    Ok(Some(
        recorded.ok_or_else(|| say(NotSaved::NoSuchRelease, text))?,
    ))
}

pub fn update(config: &Config, request: PolicyChange) -> Result<PackagePolicy> {
    let _deployment = fs::lock(&config.deployment_lock, false)?.ok_or_else(|| {
        let text = "deployment in progress; retry after it completes";
        say(NotSaved::Deploying, text)
    })?;
    let directory = config.packages_directory();
    fs::private_directory(&directory)?;
    let _lock = fs::lock(&directory.join("policy.lock"), true)?
        .ok_or_else(|| say(NotSaved::Busy, "another policy change is in progress"))?;
    let mut saved = Policies::load(config)?;
    if saved.revision != request.expected_revision {
        let text = "stale policy revision; refresh before saving";
        return Err(say(NotSaved::Changed, text));
    }
    let entry = config
        .package_registry
        .packages
        .iter()
        .find(|p| p.policy.package == request.package)
        .ok_or_else(|| say(NotSaved::NotConfigured, "unconfigured package"))?;
    let mut policy = saved
        .overrides
        .get(&request.package)
        .unwrap_or(&entry.policy)
        .clone();
    policy.source = request.source;
    let runner = config.runner();
    let profiles = Profiles {
        config,
        runner: &runner,
    };
    let vendor_tool = tool(&policy.package);
    let pin = request.pin.as_ref();
    let _vendor_lock = if let Some(tool) = vendor_tool {
        let pinned = pin_vendor(&profiles, tool, &entry.policy, &policy.source, pin)?;
        policy.pin = pinned.1;
        Some(pinned.0)
    } else {
        if !entry.allows(&policy.source) {
            let text = "the configuration does not allow this source for the package";
            return Err(say(NotSaved::SourceNotAllowed, text));
        }
        policy.pin = pin_recorded(&directory, &policy, pin)?;
        None
    };
    validate_policy(config, entry, &policy)?;
    saved.revision = saved
        .revision
        .checked_add(1)
        .context("policy revision exhausted")?;
    saved
        .overrides
        .insert(policy.package.clone(), policy.clone());
    fs::write_json(&Policies::path(config), &saved, 0o644)?;
    if let Some(tool) = vendor_tool
        && policy.pin.is_none()
    {
        fs::remove(&profiles.directory(tool).join("hold.json"))?;
    }
    shown(config, &policy.package)?.context("the saved policy is gone")
}

/// Answers the connection that systemd accepted.
pub async fn serve(config: &Config, runner: &Runner, stream: UnixStream) -> Result<()> {
    let door = Door::Changes;
    let service = Arc::new(Service {
        allowed: may_ask(config, door, &stream)?,
        config: Arc::new(config.clone()),
        runner: runner.clone(),
    });
    serve_connection(stream, service, limits(door), told_to_end(runner)).await
}

struct Service {
    config: Arc<Config>,
    runner: Runner,
    allowed: bool,
}

shelllist_daemon_tokio::serve_tables! {
    service: Service;
    daemon: UpdatePolicy;
    tables: [policy];
}

impl Service {
    async fn saves<T: Send + 'static>(
        &self,
        save: impl FnOnce(&Config) -> Result<T> + Send + 'static,
    ) -> Answer<T, NotSaved> {
        if !self.allowed {
            return Err(Refused::Said(NotSaved::NotYours));
        }
        let config = self.config.clone();
        let saved = tokio::task::spawn_blocking(move || save(&config));
        saved
            .await
            .map_err(anyhow::Error::from)
            .flatten()
            .map_err(refusal)
    }
}

impl Handler for Service {
    type Caller = Asker;

    async fn set(&self, change: PolicyChange, _: Asker) -> Answer<PackagePolicy, NotSaved> {
        self.saves(move |config| update(config, change)).await
    }

    async fn set_builds(&self, change: BuildChange, _: Asker) -> Answer<BuildsSaved, NotSaved> {
        if !self.allowed {
            return Err(Refused::Said(NotSaved::NotYours));
        }
        let saved = crate::building::change(&self.config, &self.runner, change).await;
        let saved = saved.map_err(refusal)?;
        // What waits is begun now, and not when the next check has ended.
        if saved.settings.in_background
            && let Err(error) = crate::building::begin_waiting(&self.runner).await
        {
            // It is saved all the same, and the next check starts it.
            tracing::warn!(error = format!("{error:#}"), "the build was not started");
        }
        Ok(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::{serve, update, view};
    use crate::{
        building,
        config::Config,
        fs,
        test_packages::{candidate, record, register},
    };
    use shelllist_daemon_core::{
        BlockingCaller, api::CallTo, blocking_caller::NoAnswer, socket::Refused,
    };
    use shelllist_daemon_tokio::frames::refusal;
    use std::time::Duration;
    use update_api::{
        UpdatePolicy,
        building::{BuildChange, BuildSettings, StopWarning},
        params::{Pin, PolicyChange, PolicyParams},
        policy::{Set, SetBuilds},
        refusals::{NoPolicy, NotSaved},
        software::Choice,
    };

    fn of(package: &str) -> PolicyParams {
        PolicyParams {
            package: package.into(),
            store_path: None,
        }
    }
    fn refused(config: &Config, change: &PolicyChange) -> Refused<NotSaved> {
        refusal(update(config, change.clone()).unwrap_err())
    }
    /// A package from two sources, and one recorded release of it.
    fn configured(root: &std::path::Path) -> (Config, PolicyChange) {
        let mut config = crate::test_config::config(root);
        drop(fs::lock(&config.deployment_lock, true).unwrap());
        register(&mut config, &["stable", "unstable"]);
        record(&config, &[candidate("1.0", 11)]);
        let change = PolicyChange {
            package: "editor".into(),
            source: "stable".into(),
            pin: Some(Pin::Release("1.0".into())),
            expected_revision: 0,
        };
        (config, change)
    }

    #[test]
    fn pin_unpin_and_source_changes_preserve_age_and_reject_stale_saves() {
        let root = tempfile::tempdir().unwrap();
        let (config, mut change) = configured(root.path());
        let ledger = config.packages_directory().join("availability.json");
        let before = std::fs::read(&ledger).unwrap();
        assert_eq!(view(&config, &of("unconfigured")).unwrap(), None);
        let pinned = update(&config, change.clone()).unwrap();
        assert_eq!(pinned.revision, 1);
        assert_eq!(pinned.policy.pin.as_deref(), Some("1.0"));
        let only = Choice {
            release: "1.0".into(),
            version: "1.0".into(),
        };
        assert_eq!(pinned.choices, [only]);
        assert_eq!(pinned.sources, ["stable", "unstable"]);
        assert_eq!(view(&config, &of("editor")).unwrap(), Some(pinned));
        assert_eq!(refused(&config, &change), Refused::Said(NotSaved::Changed));
        change.expected_revision = 1;
        for pin in [Pin::Release("unrecorded".into()), Pin::Installed] {
            change.pin = Some(pin);
            let why = refused(&config, &change);
            assert_eq!(why, Refused::Said(NotSaved::NoSuchRelease));
        }
        change.pin = None;
        change.source = "untrusted".into();
        let why = refused(&config, &change);
        assert_eq!(why, Refused::Said(NotSaved::SourceNotAllowed));
        change.package = "unconfigured".into();
        let why = refused(&config, &change);
        assert_eq!(why, Refused::Said(NotSaved::NotConfigured));
        change.package = "editor".into();
        change.source = "unstable".into();
        let held = fs::lock(&config.deployment_lock, false).unwrap().unwrap();
        let why = refused(&config, &change);
        assert_eq!(why, Refused::Said(NotSaved::Deploying));
        drop(held);
        let changed = update(&config, change).unwrap();
        assert_eq!(changed.revision, 2);
        assert_eq!(changed.policy.source, "unstable");
        assert_eq!(changed.policy.pin, None);
        assert_eq!(before, std::fs::read(&ledger).unwrap());
    }

    #[test]
    fn a_path_of_the_running_system_stands_for_its_package_as_long_as_it_is_there() {
        let root = tempfile::tempdir().unwrap();
        let (config, _) = configured(root.path());
        let directory = config.active_system.join("etc/shelllist");
        std::fs::create_dir_all(&directory).unwrap();
        std::fs::write(
            directory.join("application-inventory.json"),
            r#"{"packages":[{"name":"Editor","package_id":"editor","store_path":"/nix/store/x-editor"}]}"#,
        )
        .unwrap();
        let at = |path: &str| PolicyParams {
            store_path: Some(path.into()),
            ..of("")
        };
        let found = view(&config, &at("/nix/store/x-editor")).unwrap().unwrap();
        assert_eq!(found.policy.package, "editor");
        let gone = view(&config, &at("/nix/store/y-editor")).unwrap_err();
        assert_eq!(
            refusal::<NoPolicy>(gone),
            Refused::Said(NoPolicy::NotInstalled)
        );
        let long = view(&config, &of(&"x".repeat(257))).unwrap_err();
        assert!(matches!(refusal::<NoPolicy>(long), Refused::Invalid { .. }));
    }

    /// One question over a connection of its own, as systemd accepts it. Who asks is whoever
    /// runs the tests.
    async fn ask<M>(config: &Config, params: M::Params) -> Result<M::Result, NoAnswer<NotSaved>>
    where
        M: CallTo<UpdatePolicy, Refused = NotSaved>,
        M::Params: Send + 'static,
        M::Result: Send + 'static,
    {
        let (ours, theirs) = tokio::net::UnixStream::pair().unwrap();
        let call = tokio::task::spawn_blocking(move || {
            let stream = theirs.into_std().unwrap();
            stream.set_nonblocking(false).unwrap();
            let long = Duration::from_secs(5);
            let mut caller = BlockingCaller::over(UpdatePolicy, stream, long).unwrap();
            caller.call::<M>(&params, long)
        });
        serve(config, &config.runner(), ours).await.unwrap();
        call.await.unwrap()
    }

    #[tokio::test]
    async fn only_whose_system_it_is_may_decide() {
        let root = tempfile::tempdir().unwrap();
        let (config, change) = configured(root.path());
        let somebody_else = Config {
            username: "nobody".into(),
            ..config.clone()
        };
        let refused = ask::<Set>(&somebody_else, change.clone()).await;
        assert!(matches!(
            refused,
            Err(NoAnswer::Refused(Refused::Said(NotSaved::NotYours)))
        ));
        assert_eq!(view(&config, &of("editor")).unwrap().unwrap().revision, 0);
        let saved = ask::<Set>(&config, change).await;
        assert_eq!(saved.unwrap().revision, 1);

        let chosen = BuildSettings {
            in_background: true,
            on_battery: false,
        };
        let change = BuildChange {
            settings: chosen,
            warning: StopWarning::NotShown,
        };
        let refused = ask::<SetBuilds>(&somebody_else, change).await;
        assert!(matches!(
            refused,
            Err(NoAnswer::Refused(Refused::Said(NotSaved::NotYours)))
        ));
        let now = || building::chosen(&config).unwrap();
        assert_eq!(now(), BuildSettings::default(), "both are off");
        let saved = ask::<SetBuilds>(&config, change).await;
        assert_eq!(saved.unwrap().settings, chosen);
        assert_eq!(now(), chosen);
    }
}

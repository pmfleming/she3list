//! Shared, user-owned software catalog. What the update daemon says is evidence, never
//! launch instructions. Desktop identities remain the launcher's exact IDs.
use crate::{catalog::Catalog, settings::SettingsStore};
use anyhow::{Context, Result};
pub(crate) use app_api::software::{
    Installation, Record, Release, ReleaseState, Snapshot, UpdateRoute,
};
use shelllist_daemon_core::{
    BlockingCaller, api::Daemon as _, blocking_caller::NoAnswer, socket::Refused,
};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};
use update_api::{
    UpdateDaemon,
    refusals::NoWorker,
    session,
    software::{Applications, Installed, Inventory, Software, ToolReport},
};
#[cfg(test)]
mod tests;

fn release_state(
    release: Option<&Release>,
    version: Option<&str>,
    route: UpdateRoute,
) -> ReleaseState {
    if route == UpdateRoute::Local {
        return ReleaseState::Local;
    }
    let Some(release) = release else {
        return ReleaseState::Unsupported;
    };
    if release.error.is_some() {
        return ReleaseState::Failed;
    }
    let Some(latest) = release.version.as_deref() else {
        return ReleaseState::NotChecked;
    };
    if release.stale {
        return ReleaseState::Cached;
    }
    if version == Some(latest) {
        return ReleaseState::Current;
    }
    let numeric = |v: &str| {
        let mut parts = v
            .split('.')
            .map(str::parse::<u64>)
            .collect::<Result<Vec<_>, _>>()
            .ok()?;
        while parts.last() == Some(&0) {
            parts.pop();
        }
        Some(parts)
    };
    match version
        .and_then(numeric)
        .zip(numeric(latest))
        .map(|(local, remote)| remote.cmp(&local))
    {
        Some(std::cmp::Ordering::Equal) => ReleaseState::Current,
        Some(std::cmp::Ordering::Greater) => ReleaseState::Newer,
        _ => ReleaseState::Different,
    }
}
/// What the update daemon said last, and why it could not say it again.
#[derive(Debug, Clone, Default)]
pub(crate) struct Observations {
    pub said: Option<Software>,
    pub error: Option<String>,
}
impl Observations {
    fn inventory(&self) -> Option<&Inventory> {
        match &self.said.as_ref()?.applications {
            Applications::Known(inventory) => Some(inventory),
            Applications::Unknown { .. } => None,
        }
    }
    fn stale(&self) -> bool {
        self.error.is_some()
    }
    /// Why nobody can say what is installed now.
    fn why(&self) -> Option<String> {
        self.error
            .clone()
            .or_else(|| match &self.said.as_ref()?.applications {
                Applications::Known(_) => None,
                Applications::Unknown { why } => Some(why.clone()),
            })
    }
    fn tool(&self, id: &str) -> Option<&ToolReport> {
        let mut tools = self.said.iter().flat_map(|it| &it.tools);
        tools.find(|it| it.tool.name() == id)
    }
}

/// Asks the update daemon at `socket`.
pub(crate) async fn ask(socket: Option<PathBuf>) -> Result<Software> {
    let socket =
        socket.context("The installed versions are not known: XDG_RUNTIME_DIR names no folder")?;
    tokio::task::spawn_blocking(move || ask_blocking(&socket)).await?
}

fn ask_blocking(socket: &Path) -> Result<Software> {
    // More than that daemon takes at most, with the worker that it starts.
    const PATIENCE: Duration = Duration::from_secs(6);
    let mut updates = BlockingCaller::connect(UpdateDaemon, socket, PATIENCE)
        .context("The installed versions are not known")?;
    updates
        .call::<session::Software>(&(), PATIENCE)
        .map_err(|why| {
            let why = match why {
                NoAnswer::Refused(Refused::Said(why)) => match why {
                    NoWorker::NotReached => "the update worker does not start".into(),
                    NoWorker::OtherBuild => "the update worker is from another build".into(),
                    NoWorker::Silent => "the update worker says nothing in time".into(),
                },
                why => why.to_string(),
            };
            anyhow::anyhow!("The installed versions are not known: {why}")
        })
}

/// The catalog of this run. It is put together at each start and answered from memory. No
/// database remembers it, because a scan and the update daemon find everything in it again.
pub(crate) struct Cache {
    pub observations: Arc<Observations>,
    pub attempted: Option<Instant>,
    /// The socket of the update daemon. `None`: there is no folder for sockets, so nobody is
    /// asked, and what is installed is not known.
    pub updates: Option<PathBuf>,
    current: Option<Arc<Snapshot>>,
}

impl Cache {
    pub(crate) fn new(runtime_dir: Option<&Path>) -> Self {
        let updates = runtime_dir.map(|it| it.join(format!("{}.sock", UpdateDaemon::SOCKET)));
        Self {
            observations: Arc::default(),
            attempted: None,
            updates,
            current: None,
        }
    }

    /// The catalog now. An unchanged composition keeps its observation time.
    pub(crate) fn current(&mut self, catalog: &Catalog, settings: &SettingsStore) -> Arc<Snapshot> {
        let next = compose(catalog, settings, &self.observations);
        match &self.current {
            Some(current) if current.revision == next.revision => Arc::clone(current),
            _ => Arc::clone(self.current.insert(Arc::new(next))),
        }
    }
}

/// A package beside what was seen of it.
struct Seen<'a>(&'a Installed);

impl Seen<'_> {
    fn installation(&self, observations: &Observations) -> Installation {
        let package = &self.0.package;
        let tool = package.vendor_tool.as_deref();
        let tool = tool.and_then(|id| observations.tool(id));
        let active = tool.and_then(|it| it.installed_version.clone());
        let release = tool
            .and_then(tool_release)
            .or_else(|| self.0.release.as_ref().map(release))
            .map(|mut release| {
                release.stale |= observations.stale();
                release
            });
        let update_route = self.route();
        let release_state = release_state(
            release.as_ref(),
            active.as_deref().or(package.version.as_deref()),
            update_route,
        );
        Installation {
            stale: observations.stale(),
            scope: package.scope.clone(),
            package_name: package.name.clone(),
            store_path: package.store_path.clone(),
            declared_version: package.version.clone(),
            version_origin: if active.is_some() {
                "active-profile"
            } else {
                "generation"
            }
            .into(),
            active_version: active,
            release,
            update_route: Some(update_route),
            release_state: Some(release_state),
            channel: package.channel.clone(),
        }
    }

    fn route(&self) -> UpdateRoute {
        let package = &self.0.package;
        if package.vendor_tool.is_some() {
            return UpdateRoute::Vendor;
        }
        if package.kind.as_deref() == Some("local-helper") {
            return UpdateRoute::Local;
        }
        match package.update_route.as_deref() {
            Some("nixos") => UpdateRoute::Nixos,
            Some("vendor") => UpdateRoute::Vendor,
            Some("self-updater") => UpdateRoute::SelfUpdater,
            Some("local") => UpdateRoute::Local,
            _ if package.store_path.is_some() => UpdateRoute::Nixos,
            _ => UpdateRoute::Unknown,
        }
    }

    /// The catalog records this package belongs to: an explicit reviewed
    /// desktop ID, or the exact store output owning the desktop file. Never
    /// infer identity from display names.
    fn owns(&self, id: &str, owner: Option<&String>) -> bool {
        let package = &self.0.package;
        package.desktop_ids.iter().any(|desktop| desktop == id)
            || package
                .store_path
                .as_ref()
                .is_some_and(|path| owner == Some(path))
    }

    fn fallback_record(&self) -> Record {
        let package = &self.0.package;
        Record {
            id: format!("package:{}", package.name),
            name: package.name.clone(),
            icon: "application-x-executable".into(),
            kind: package.kind.clone().unwrap_or_else(|| "system".into()),
            category: String::new(),
            installations: Vec::new(),
        }
    }
}

fn release(seen: &update_api::software::Release) -> Release {
    Release {
        version: seen.version.clone(),
        source: seen.source.clone(),
        checked_at: seen.checked_at,
        attempted_at: seen.attempted_at,
        stale: seen.stale,
        error: seen.error.clone(),
    }
}

/// The latest successful release a vendor tool observed.
fn tool_release(tool: &ToolReport) -> Option<Release> {
    let source = tool.latest_release.as_ref()?.source.clone();
    let version = tool.latest_version.clone()?;
    let checked_at = tool.last_successful_check?;
    Some(Release {
        version: Some(version),
        source,
        checked_at: Some(checked_at),
        attempted_at: tool.last_attempt.or(Some(checked_at)),
        stale: tool.stale,
        // Installation/build failures do not invalidate successful release observations.
        error: None,
    })
}

pub(crate) fn compose(
    catalog: &Catalog,
    settings: &SettingsStore,
    observations: &Observations,
) -> Snapshot {
    let owners: BTreeMap<_, _> = catalog
        .entries
        .iter()
        .map(|entry| (entry.id.as_str(), entry.store_path()))
        .collect();
    let mut records: BTreeMap<String, Record> = catalog
        .entries
        .iter()
        .map(|entry| {
            (
                entry.id.clone(),
                Record {
                    id: entry.id.clone(),
                    name: entry.name.clone(),
                    icon: entry.icon.clone(),
                    kind: entry.kind().into(),
                    category: settings.category_for(&entry.id, &entry.categories).into(),
                    installations: Vec::new(),
                },
            )
        })
        .collect();
    let inventory = observations.inventory();
    for package in inventory.iter().flat_map(|it| &it.packages).map(Seen) {
        let installation = package.installation(observations);
        let mut owned = records.iter_mut().filter(|(id, _)| {
            owners
                .get(id.as_str())
                .is_some_and(|path| package.owns(id, path.as_ref()))
        });
        if let Some((_, first)) = owned.next() {
            // Only additional desktop identities need a copy of the installation.
            for (_, record) in owned {
                record.installations.push(installation.clone());
            }
            first.installations.push(installation);
        } else {
            let record = package.fallback_record();
            records
                .entry(record.id.clone())
                .or_insert(record)
                .installations
                .push(installation);
        }
    }
    let mut entries: Vec<_> = records.into_values().collect();
    for record in &mut entries {
        record.installations.sort_by(|a, b| {
            (
                &a.scope,
                &a.package_name,
                &a.store_path,
                &a.declared_version,
            )
                .cmp(&(
                    &b.scope,
                    &b.package_name,
                    &b.store_path,
                    &b.declared_version,
                ))
        });
        record.installations.dedup();
    }
    entries.sort_by_cached_key(|r| {
        (
            group_rank(&r.kind),
            r.category.clone(),
            r.name.to_lowercase(),
            r.id.clone(),
        )
    });
    let available = inventory.is_some() && !observations.stale();
    let error = observations.why();
    let total = inventory.map_or(0, |it| it.total as usize);
    let revision = crate::metrics::revision(&(&entries, available, &error, total));
    Snapshot {
        revision,
        observed_at: crate::history::now_milliseconds() / 1000,
        inventory_available: available,
        inventory_total: total,
        inventory_included: inventory.map_or(0, |it| it.packages.len()),
        error,
        entries,
    }
}
fn group_rank(kind: &str) -> u8 {
    match kind {
        "desktop-application" => 0,
        "desktop-shortcut" => 1,
        "command-line" => 2,
        "system" => 3,
        _ => 4,
    }
}

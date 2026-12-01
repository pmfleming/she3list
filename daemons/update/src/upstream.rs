//! Remote flake-input observations: what each base input follows, its newest
//! upstream revision and when the check first saw it. Observation is independent
//! of baseline approval, locks and builds, so a broken build or an unapproved
//! configuration can never hide how far behind the base system is. Input ages
//! share the package availability directory, its first-observation clock and
//! the configured waiting period.
use crate::{config::Config, fs, process::Runner};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{collections::BTreeMap, path::Path};

pub const FILE_NAME: &str = "inputs.json";
/// Revisions kept per input; enough to hold every candidate inside a waiting period.
const KEEP: usize = 16;
const DAY: u64 = 86400;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Observation {
    pub revision: String,
    /// Upstream commit date, not when it was observed.
    pub last_modified: u64,
    /// First check that saw this revision; the waiting period starts here.
    pub first_seen: u64,
    /// The exact lock node attributes (`type`, `owner`, `repo`, `rev`, `narHash`,
    /// `lastModified`) an update writes for this revision.
    pub locked: Value,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Record {
    pub reference: String,
    pub observations: Vec<Observation>,
    pub checked_at: Option<u64>,
    pub error: Option<String>,
}
impl Record {
    pub fn latest(&self) -> Option<&Observation> {
        self.observations.iter().max_by_key(|o| o.last_modified)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Ledger {
    pub schema_version: u32,
    pub inputs: BTreeMap<String, Record>,
}
impl Default for Ledger {
    fn default() -> Self {
        Self {
            schema_version: 1,
            inputs: BTreeMap::new(),
        }
    }
}
impl Ledger {
    pub fn load(directory: &Path) -> Result<Self> {
        let ledger: Self = match fs::optional_bounded(
            &directory.join(FILE_NAME),
            4 * 1024 * 1024,
            "input ledger too large",
        )? {
            Some(bytes) => serde_json::from_slice(&bytes)?,
            None => Self::default(),
        };
        ensure!(
            ledger.schema_version == 1 && ledger.inputs.len() <= 64,
            "invalid input ledger"
        );
        Ok(ledger)
    }
    pub fn save(&self, directory: &Path) -> Result<()> {
        fs::private_directory(directory)?;
        fs::write_json(&directory.join(FILE_NAME), self, 0o644)
    }
    /// Record one successful observation. A revision keeps the time it was first seen.
    pub fn record(&mut self, name: &str, reference: &str, locked: &Value, at: u64) -> Result<()> {
        let revision = locked["rev"]
            .as_str()
            .filter(|rev| revision(rev))
            .context("input metadata has no commit revision")?
            .to_owned();
        let last_modified = locked["lastModified"]
            .as_u64()
            .context("input metadata has no commit date")?;
        let mut locked = locked.clone();
        if let Some(object) = locked.as_object_mut() {
            // Metadata-only marker; lock files never carry it.
            object.remove("__final");
        }
        ensure!(
            locked["narHash"]
                .as_str()
                .is_some_and(|h| h.starts_with("sha256-")),
            "input metadata has no content hash"
        );
        let record = self.inputs.entry(name.to_owned()).or_default();
        if record.reference != reference {
            // A different branch or repository has its own history.
            *record = Record {
                reference: reference.to_owned(),
                ..Record::default()
            };
        }
        match record
            .observations
            .iter_mut()
            .find(|o| o.revision == revision)
        {
            Some(old) => old.locked = locked,
            None => record.observations.push(Observation {
                revision,
                last_modified,
                first_seen: at,
                locked,
            }),
        }
        record.observations.sort_by_key(|o| o.first_seen);
        let excess = record.observations.len().saturating_sub(KEEP);
        record.observations.drain(..excess);
        record.checked_at = Some(at);
        record.error = None;
        Ok(())
    }
}

fn revision(value: &str) -> bool {
    (value.len() == 40 || value.len() == 64) && value.bytes().all(|b| b.is_ascii_hexdigit())
}
fn safe(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 200
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._-/".contains(&b))
}

/// One root input of the configuration lock that owns its own pin.
#[derive(Clone, Debug)]
pub struct RootInput {
    pub name: String,
    pub node: String,
    pub original: Value,
    pub locked: Value,
}
impl RootInput {
    pub fn pinned(&self) -> bool {
        self.original["rev"].is_string()
    }
    /// What the input follows, as the configuration declares it.
    pub fn follows(&self) -> String {
        if self.pinned() {
            "fixed commit".into()
        } else {
            self.original["ref"]
                .as_str()
                .map_or_else(|| "default branch".into(), str::to_owned)
        }
    }
    /// `stable` (a release branch), `unstable` (a rolling branch) or `pinned`.
    pub fn channel(&self) -> &'static str {
        if self.pinned() {
            return "pinned";
        }
        let reference = self.original["ref"].as_str().unwrap_or("");
        let release = ["nixos-", "release-", "nixpkgs-"].iter().any(|prefix| {
            reference.strip_prefix(prefix).is_some_and(|rest| {
                let version = rest.split('-').next().unwrap_or("");
                version.len() == 5
                    && version.as_bytes()[2] == b'.'
                    && version
                        .bytes()
                        .enumerate()
                        .all(|(i, b)| i == 2 || b.is_ascii_digit())
            })
        });
        if self.reference().is_none() {
            "custom"
        } else if release {
            "stable"
        } else {
            "unstable"
        }
    }
    /// The flake reference whose newest revision this input would move to.
    /// Fixed commits and unsupported fetchers are never checked.
    pub fn reference(&self) -> Option<String> {
        if self.pinned() {
            return None;
        }
        let o = &self.original;
        let branch = match o["ref"].as_str() {
            Some(reference) if safe(reference) => Some(reference),
            Some(_) => return None,
            None => None,
        };
        let (base, separator) = match o["type"].as_str()? {
            kind @ ("github" | "gitlab" | "sourcehut") => {
                let (owner, repo) = (o["owner"].as_str()?, o["repo"].as_str()?);
                if !safe(owner) || !safe(repo) || o.get("host").is_some() {
                    return None;
                }
                (format!("{kind}:{owner}/{repo}"), "/")
            }
            "git" => {
                let url = o["url"].as_str()?;
                if !safe(url.strip_prefix("https://")?) {
                    return None;
                }
                (format!("git+{url}"), "?ref=")
            }
            _ => return None,
        };
        Some(match branch {
            Some(branch) => format!("{base}{separator}{branch}"),
            None => base,
        })
    }
}

type Object = serde_json::Map<String, Value>;

/// A version-7 lock's nodes and its bounded root inputs.
pub(crate) fn lock_roots(lock: &Value) -> Result<(&Object, &Object)> {
    ensure!(
        lock["version"] == 7,
        "Unsupported configuration lock version"
    );
    let root = lock["root"].as_str().context("Missing lock root")?;
    let nodes = lock["nodes"].as_object().context("Missing lock nodes")?;
    let inputs = nodes.get(root).context("Missing root node")?["inputs"]
        .as_object()
        .context("Missing root inputs")?;
    ensure!(inputs.len() <= 64, "Too many configuration inputs");
    Ok((nodes, inputs))
}

/// The `original` and `locked` metadata of an input's lock node.
pub(crate) fn input_node<'a>(nodes: &'a Object, node: &str) -> Result<(&'a Value, &'a Value)> {
    let value = nodes.get(node).context("Missing input node")?;
    let (original, locked) = (&value["original"], &value["locked"]);
    ensure!(
        original.is_object() && locked.is_object(),
        "Missing input lock metadata"
    );
    Ok((original, locked))
}

/// Local worktrees are not remote package revisions; local-build captures them.
pub(crate) fn local_source(original: &Value) -> bool {
    original["type"] == "path"
        || original["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("file:") || url.starts_with("git+file:"))
}

/// Root inputs with their own pin. Follows references and local checkouts
/// (rebuilt from their worktrees, never updated) are excluded.
pub fn root_inputs(lock: &Value, manual: &[String]) -> Result<Vec<RootInput>> {
    let (nodes, inputs) = lock_roots(lock)?;
    let mut result = Vec::new();
    for (name, reference) in inputs {
        let Some(node) = reference.as_str() else {
            continue;
        };
        let (original, locked) = input_node(nodes, node)?;
        if local_source(original) || manual.contains(name) {
            continue;
        }
        result.push(RootInput {
            name: name.clone(),
            node: node.to_owned(),
            original: original.clone(),
            locked: locked.clone(),
        });
    }
    Ok(result)
}

pub fn live_lock(config: &Config) -> Result<Value> {
    Ok(serde_json::from_slice(&fs::read_bounded(
        &config.flake_directory.join("flake.lock"),
        1024 * 1024,
        "Configuration lock too large",
    )?)?)
}

async fn metadata(runner: &Runner, input: &RootInput) -> Result<Value> {
    // Fetch source metadata without resolving its flake graph. The checker's
    // fetch attributes come from the validated reference, never a Nix expression
    // or arbitrary fetcher options from the writable lock.
    let mut fetch = serde_json::Map::new();
    let keys: &[_] = if input.original["type"] == "git" {
        &["type", "url", "ref"]
    } else {
        &["type", "owner", "repo", "ref"]
    };
    for &key in keys {
        if let Some(value) = input.original.get(key) {
            fetch.insert(key.into(), value.clone());
        }
    }
    let attributes = serde_json::to_string(&serde_json::to_string(&fetch)?)?;
    let output = runner
        .run(
            "nix",
            &[
                "eval",
                "--json",
                "--impure",
                "--expr",
                &format!("builtins.fetchTree (builtins.fromJSON {attributes})"),
            ],
        )
        .await?;
    let evidence: Value = serde_json::from_slice(&output)?;
    let mut locked = input.locked.clone();
    let attrs = locked
        .as_object_mut()
        .context("missing locked attributes")?;
    for key in ["rev", "lastModified", "narHash", "revCount"] {
        if let Some(value) = evidence.get(key) {
            attrs.insert(key.to_owned(), value.clone());
        } else {
            attrs.remove(key);
        }
    }
    Ok(locked)
}

/// Read the deployed input evidence for the active system whenever available.
fn active_lock(config: &Config) -> Result<Option<Value>> {
    let Some(approval) = crate::transaction::read_approval(config)? else {
        return Ok(None);
    };
    let Some(hash) = approval.deployed_lock else {
        return Ok(None);
    };
    if std::fs::canonicalize(&config.active_system).ok().as_ref() != Some(&approval.system) {
        return Ok(None);
    }
    Ok(Some(serde_json::from_slice(&crate::deployed::load(
        config, &hash,
    )?)?))
}

/// Network check of every remote root input. Each failure is recorded on its
/// input and never hides the others. Requires the package directory's owner.
pub async fn observe(config: &Config, runner: &Runner) -> Result<Ledger> {
    let active = active_lock(config).ok().flatten();
    let live_approved = active.is_some();
    let lock = match active {
        Some(lock) => lock,
        None => live_lock(config)?,
    };
    let inputs = root_inputs(&lock, &config.manual_inputs)?;
    let directory = config.packages_directory();
    fs::private_directory(&directory)?;
    let _lock = fs::lock(&directory.join("inputs.lock"), true)?
        .context("input observation is already running")?;
    let mut ledger = Ledger::load(&directory)?;
    ledger
        .inputs
        .retain(|name, _| inputs.iter().any(|i| &i.name == name));
    for input in &inputs {
        let Some(reference) = input.reference() else {
            ledger.inputs.remove(&input.name);
            continue;
        };
        let result = async {
            ensure!(
                input.original["type"] != "git" || live_approved,
                "custom Git URL needs an approved lock before it can be checked"
            );
            let locked = metadata(runner, input).await?;
            ledger.record(&input.name, &reference, &locked, crate::job::now())
        }
        .await;
        if let Err(error) = result {
            let record = ledger.inputs.entry(input.name.clone()).or_default();
            if record.reference != reference {
                *record = Record {
                    reference: reference.clone(),
                    ..Record::default()
                };
            }
            record.error = Some(format!("{error:#}").chars().take(2000).collect());
        }
    }
    ledger.save(&directory)?;
    Ok(ledger)
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Point {
    pub revision: String,
    pub at: u64,
}
impl Point {
    fn of(observation: &Observation) -> Self {
        Self {
            revision: observation.revision.clone(),
            at: observation.last_modified,
        }
    }
}

/// Display and pending-set facts for one base input. Day counts compare
/// upstream commit dates only: zero when the installed revision is the newest.
#[derive(Clone, Debug, Serialize)]
pub struct BaseInput {
    pub name: String,
    pub title: String,
    pub follows: String,
    pub channel: &'static str,
    pub pinned: bool,
    pub installed: Option<Point>,
    pub latest: Option<Point>,
    /// The newest revision past its waiting period that is newer than installed.
    pub eligible: Option<Point>,
    /// When the displayed latest revision leaves its waiting period.
    pub eligible_at: Option<u64>,
    pub behind_days: Option<u64>,
    pub checked_at: Option<u64>,
    pub error: Option<String>,
}

pub fn title(name: &str) -> String {
    match name {
        "nixpkgs" => "NixOS".into(),
        "home-manager" => "Home Manager".into(),
        other => other.into(),
    }
}

pub fn describe(input: &RootInput, record: Option<&Record>, delay: u64, now: u64) -> BaseInput {
    // Visibility checks can run on an edited lock. Evidence for another
    // branch (even in the same repository) must not migrate with that edit.
    let reference = input.reference();
    let record = record.filter(|r| reference.as_deref() == Some(r.reference.as_str()));
    let installed = match (
        input.locked["rev"].as_str(),
        input.locked["lastModified"].as_u64(),
    ) {
        (Some(revision), Some(at)) => Some(Point {
            revision: revision.to_owned(),
            at,
        }),
        _ => None,
    };
    let newer = || {
        record
            .into_iter()
            .flat_map(|r| &r.observations)
            .filter(|o| {
                installed
                    .as_ref()
                    .is_some_and(|p| o.last_modified > p.at && p.revision != o.revision)
            })
    };
    let matured = |o: &&Observation| o.first_seen.saturating_add(delay) <= now;
    let latest = record.and_then(Record::latest);
    BaseInput {
        name: input.name.clone(),
        title: title(&input.name),
        follows: input.follows(),
        channel: input.channel(),
        pinned: input.pinned(),
        eligible: newer()
            .filter(matured)
            .max_by_key(|o| o.last_modified)
            .map(Point::of),
        eligible_at: newer()
            .find(|o| latest == Some(*o) && !matured(o))
            .map(|o| o.first_seen.saturating_add(delay)),
        behind_days: latest
            .zip(installed.as_ref())
            .map(|(latest, installed)| latest.last_modified.saturating_sub(installed.at) / DAY),
        latest: latest.map(Point::of),
        installed,
        checked_at: record.and_then(|r| r.checked_at),
        error: record.and_then(|r| r.error.clone()),
    }
}

/// Every remote root input of the live configuration lock, joined with the ledger.
pub fn report(config: &Config, now: u64) -> Result<Vec<BaseInput>> {
    let lock = match active_lock(config).ok().flatten() {
        Some(lock) => lock,
        None => live_lock(config)?,
    };
    let inputs = root_inputs(&lock, &config.manual_inputs)?;
    let ledger = Ledger::load(&config.packages_directory())?;
    Ok(inputs
        .iter()
        .map(|input| {
            describe(
                input,
                ledger.inputs.get(&input.name),
                config.delay_seconds,
                now,
            )
        })
        .collect())
}

/// Set a root input's locked attributes to an observed revision. The original
/// (what the configuration follows) never changes; followers move with it.
pub fn advance(lock: &mut Value, name: &str, observation: &Observation) -> Result<()> {
    let root = lock["root"]
        .as_str()
        .context("missing lock root")?
        .to_owned();
    let node = lock["nodes"][&root]["inputs"][name]
        .as_str()
        .context("input is not a direct root input")?
        .to_owned();
    let entry = &mut lock["nodes"][&node];
    let current = &entry["locked"];
    let wanted = &observation.locked;
    // An observation may change the revision, date and content hash. The
    // fetcher, host, location and all other fetch options stay as approved.
    let source = |locked: &Value| {
        let mut locked = locked.clone();
        if let Some(attrs) = locked.as_object_mut() {
            for key in ["rev", "lastModified", "narHash", "revCount", "ref"] {
                attrs.remove(key);
            }
        }
        locked
    };
    ensure!(
        source(current) == source(wanted),
        "observed {name} source differs from the lock"
    );
    if entry["original"]["rev"].is_string() {
        bail!("{name} is fixed to a commit");
    }
    ensure!(
        wanted["rev"].as_str() == Some(&observation.revision)
            && revision(&observation.revision)
            && wanted["lastModified"].as_u64() == Some(observation.last_modified)
            && current["lastModified"]
                .as_u64()
                .is_some_and(|at| at < observation.last_modified)
            && wanted["narHash"]
                .as_str()
                .is_some_and(|h| h.starts_with("sha256-")),
        "observed {name} is not a newer content-pinned revision"
    );
    for key in ["rev", "lastModified", "narHash", "revCount"] {
        let current = entry["locked"]
            .as_object_mut()
            .context("missing locked attributes")?;
        match wanted.get(key) {
            Some(value) => current.insert(key.to_owned(), value.clone()),
            None => current.remove(key),
        };
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Ledger, advance, describe, root_inputs};
    use serde_json::json;

    fn lock() -> serde_json::Value {
        json!({"version":7,"root":"root","nodes":{
            "root":{"inputs":{"nixpkgs":"nixpkgs","crane":"crane","hm":"hm","local":"local","alias":["nixpkgs"],"display":"display"}},
            "nixpkgs":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"nixos-26.05"},
                "locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":"a".repeat(40),"lastModified":10*86400,"narHash":"sha256-old"}},
            "display":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"nixos-unstable"},
                "locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":"d".repeat(40),"lastModified":1,"narHash":"sha256-d"}},
            "crane":{"original":{"type":"github","owner":"ipetkov","repo":"crane","rev":"c".repeat(40)},
                "locked":{"type":"github","owner":"ipetkov","repo":"crane","rev":"c".repeat(40),"lastModified":5}},
            "hm":{"inputs":{"nixpkgs":["nixpkgs"]},"original":{"type":"github","owner":"nix-community","repo":"home-manager"},
                "locked":{"type":"github","owner":"nix-community","repo":"home-manager","rev":"e".repeat(40),"lastModified":7}},
            "local":{"original":{"type":"git","url":"file:///home/u/p"},"locked":{"type":"git","url":"file:///home/u/p"}}}})
    }
    fn observed(rev: char, day: u64) -> serde_json::Value {
        json!({"type":"github","owner":"NixOS","repo":"nixpkgs","rev":rev.to_string().repeat(40),
            "lastModified":day*86400,"narHash":"sha256-new","__final":true})
    }

    #[test]
    fn inputs_report_follows_channels_and_never_check_fixed_or_local_sources() {
        let inputs = root_inputs(&lock(), &["manual".into()]).unwrap();
        let names: Vec<_> = inputs.iter().map(|i| i.name.as_str()).collect();
        assert_eq!(names, ["crane", "display", "hm", "nixpkgs"]);
        let by = |name: &str| inputs.iter().find(|i| i.name == name).unwrap();
        assert_eq!(
            by("nixpkgs").reference().unwrap(),
            "github:NixOS/nixpkgs/nixos-26.05"
        );
        assert_eq!(
            by("hm").reference().unwrap(),
            "github:nix-community/home-manager"
        );
        assert_eq!(by("crane").reference(), None);
        let channels: Vec<_> = inputs.iter().map(|i| (i.channel(), i.follows())).collect();
        assert_eq!(
            channels,
            [
                ("pinned", "fixed commit".into()),
                ("unstable", "nixos-unstable".into()),
                ("unstable", "default branch".into()),
                ("stable", "nixos-26.05".into())
            ]
        );
        let mut unsafe_ref = by("nixpkgs").clone();
        unsafe_ref.original["ref"] = json!("a b");
        assert_eq!(unsafe_ref.reference(), None);
        // Only HTTPS Git and forge shorthands without a custom host are checked.
        for (original, expected) in [
            (
                json!({"type":"git","url":"https://example.org/r.git","ref":"main"}),
                Some("git+https://example.org/r.git?ref=main"),
            ),
            (
                json!({"type":"git","url":"https://example.org/r.git"}),
                Some("git+https://example.org/r.git"),
            ),
            (json!({"type":"git","url":"http://example.org/r.git"}), None),
            (
                json!({"type":"gitlab","owner":"o","repo":"r","host":"git.example.org"}),
                None,
            ),
            (
                json!({"type":"tarball","url":"https://example.org/r.tar"}),
                None,
            ),
        ] {
            let mut input = by("hm").clone();
            input.original = original;
            assert_eq!(input.reference().as_deref(), expected);
        }
    }

    #[test]
    fn first_observation_starts_the_wait_and_days_compare_commit_dates() {
        let inputs = root_inputs(&lock(), &[]).unwrap();
        let nixpkgs = inputs.iter().find(|i| i.name == "nixpkgs").unwrap();
        let reference = nixpkgs.reference().unwrap();
        let mut ledger = Ledger::default();
        ledger
            .record("nixpkgs", &reference, &observed('b', 40), 100 * 86400)
            .unwrap();
        // A later check keeps the first-seen time of a revision it saw before.
        ledger
            .record("nixpkgs", &reference, &observed('b', 40), 101 * 86400)
            .unwrap();
        let record = &ledger.inputs["nixpkgs"];
        assert_eq!(record.observations.len(), 1);
        assert_eq!(record.observations[0].first_seen, 100 * 86400);
        assert!(record.observations[0].locked.get("__final").is_none());
        let delay = 3 * 86400;
        let waiting = describe(nixpkgs, Some(record), delay, 102 * 86400);
        assert_eq!(waiting.behind_days, Some(30));
        assert_eq!(
            (waiting.eligible.as_ref(), waiting.eligible_at),
            (None, Some(103 * 86400))
        );
        let eligible = describe(nixpkgs, Some(record), delay, 103 * 86400);
        assert_eq!(eligible.eligible.unwrap().at, 40 * 86400);
        // A newer revision restarts nothing for the older one, and has its own clock.
        ledger
            .record("nixpkgs", &reference, &observed('f', 45), 103 * 86400)
            .unwrap();
        let both = describe(nixpkgs, Some(&ledger.inputs["nixpkgs"]), delay, 104 * 86400);
        assert_eq!(
            (both.behind_days, both.eligible.unwrap().at),
            (Some(35), 40 * 86400)
        );
        assert_eq!(both.eligible_at, Some(106 * 86400));
        // A changed branch starts a new history; unobserved inputs have no count.
        ledger
            .record(
                "nixpkgs",
                "github:NixOS/nixpkgs/nixos-26.11",
                &observed('b', 40),
                110 * 86400,
            )
            .unwrap();
        assert_eq!(ledger.inputs["nixpkgs"].observations.len(), 1);
        assert_eq!(describe(nixpkgs, None, delay, 0).behind_days, None);
        assert!(
            ledger
                .record("nixpkgs", &reference, &json!({"rev":"short"}), 1)
                .is_err()
        );
    }

    #[test]
    fn advancing_moves_only_the_named_unpinned_input_to_the_same_source() {
        let mut lock = lock();
        let mut ledger = Ledger::default();
        ledger
            .record("nixpkgs", "r", &observed('b', 40), 1)
            .unwrap();
        let observation = ledger.inputs["nixpkgs"].observations[0].clone();
        advance(&mut lock, "nixpkgs", &observation).unwrap();
        assert_eq!(lock["nodes"]["nixpkgs"]["locked"]["rev"], "b".repeat(40));
        assert_eq!(lock["nodes"]["nixpkgs"]["original"]["ref"], "nixos-26.05");
        assert!(advance(&mut lock, "crane", &observation).is_err());
        assert!(advance(&mut lock, "alias", &observation).is_err());
        assert!(advance(&mut lock, "hm", &observation).is_err());
    }
}

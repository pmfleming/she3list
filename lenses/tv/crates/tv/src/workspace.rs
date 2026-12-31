//! The Cargo workspace under test, as `cargo metadata` describes it. Nothing is
//! compiled.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use tv_ledger::hashing;

/// The macro crate whose attributes are erased. Its own source and
/// dependencies are not part of any code hash; see DECISIONS.md.
const CONTRACT_CRATE: &str = "tv-contract";

#[derive(Deserialize)]
struct Metadata {
    packages: Vec<RawPackage>,
    workspace_members: Vec<String>,
    workspace_root: PathBuf,
    target_directory: PathBuf,
    resolve: Option<Resolve>,
}

#[derive(Deserialize)]
struct RawPackage {
    id: String,
    name: String,
    version: String,
    source: Option<String>,
    manifest_path: PathBuf,
    edition: String,
    targets: Vec<RawTarget>,
    #[serde(default)]
    metadata: serde_json::Value,
}

/// `[package.metadata.tv]` in a package's manifest.
#[derive(Default)]
struct Settings {
    test_profile: Option<String>,
    without_default_features: bool,
}

#[derive(Deserialize)]
struct RawTarget {
    name: String,
    kind: Vec<String>,
    src_path: PathBuf,
    doctest: bool,
}

#[derive(Deserialize)]
struct Resolve {
    nodes: Vec<Node>,
}

#[derive(Deserialize)]
struct Node {
    id: String,
    deps: Vec<NodeDependency>,
    features: Vec<String>,
}

#[derive(Deserialize)]
struct NodeDependency {
    pkg: String,
    dep_kinds: Vec<DependencyKind>,
}

#[derive(Deserialize)]
struct DependencyKind {
    kind: Option<String>,
}

#[derive(Deserialize)]
struct Lock {
    #[serde(default)]
    package: Vec<LockedPackage>,
}

#[derive(Deserialize)]
struct LockedPackage {
    name: String,
    version: String,
    source: Option<String>,
    checksum: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TargetKind {
    /// A library, of any crate type, or a proc-macro crate.
    Lib,
    Bin,
    Example,
    Test,
    Bench,
    BuildScript,
}

#[derive(Clone, Debug)]
pub struct Target {
    pub name: String,
    pub kind: TargetKind,
    pub source: PathBuf,
    pub doctest: bool,
}

impl Target {
    /// Unique within a package: `lib`, `bin:name`, `test:name`, and so on.
    pub fn label(&self) -> String {
        let kind = match self.kind {
            TargetKind::Lib => return "lib".to_owned(),
            TargetKind::Bin => "bin",
            TargetKind::Example => "example",
            TargetKind::Test => "test",
            TargetKind::Bench => "bench",
            TargetKind::BuildScript => "build",
        };
        format!("{kind}:{}", self.name)
    }

    /// The first segment of an item's path.
    pub fn crate_name(&self) -> String {
        let name = self.name.replace('-', "_");
        match self.kind {
            TargetKind::Lib => name,
            TargetKind::Bin => format!("{name}(bin)"),
            TargetKind::Example => format!("{name}(example)"),
            TargetKind::Test | TargetKind::Bench | TargetKind::BuildScript => {
                format!("{name}(test)")
            }
        }
    }

    /// Whether the target can hold code that ships.
    pub fn is_product(&self) -> bool {
        matches!(
            self.kind,
            TargetKind::Lib | TargetKind::Bin | TargetKind::Example
        )
    }
}

/// A package whose source is on this machine: a workspace member or a path
/// dependency.
#[derive(Clone, Debug)]
pub struct Package {
    pub id: String,
    pub name: String,
    pub member: bool,
    pub directory: PathBuf,
    pub targets: Vec<Target>,
    /// The Cargo profile its tests are built with, if not the usual one.
    pub test_profile: Option<String>,
    /// Lean proofs are about the crate without its default features, because
    /// `[package.metadata.tv]` says so.
    pub without_default_features: bool,
    /// Identity, edition and enabled features.
    summary: String,
}

pub struct Workspace {
    pub root: PathBuf,
    target_directory: PathBuf,
    pub packages: Vec<Package>,
    /// Identity of every package that is not on this machine as source.
    external: HashMap<String, String>,
    /// Normal and build dependencies, by package id.
    dependencies: HashMap<String, Vec<String>>,
}

/// The program that `cargo` runs as.
pub fn cargo() -> Command {
    Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
}

fn target_kind(kinds: &[String]) -> TargetKind {
    match kinds.first().map(String::as_str) {
        Some("bin") => TargetKind::Bin,
        Some("example") => TargetKind::Example,
        Some("test") => TargetKind::Test,
        Some("bench") => TargetKind::Bench,
        Some("custom-build") => TargetKind::BuildScript,
        _ => TargetKind::Lib,
    }
}

impl Settings {
    /// A setting that `tv` does not know is a mistake that would otherwise go
    /// unnoticed.
    fn read(metadata: &serde_json::Value) -> Result<Self> {
        let mut settings = Self::default();
        let Some(table) = metadata.get("tv") else {
            return Ok(settings);
        };
        let table = table
            .as_object()
            .context("package.metadata.tv is not a table")?;
        for (key, value) in table {
            match key.as_str() {
                "test-profile" => {
                    let name = value.as_str();
                    let name = name.with_context(|| format!("{key} must be a text"))?;
                    settings.test_profile = Some(name.to_owned());
                }
                "prove-without-default-features" => {
                    settings.without_default_features = value
                        .as_bool()
                        .with_context(|| format!("{key} must be true or false"))?;
                }
                _ => bail!("package.metadata.tv has no setting {key}"),
            }
        }
        Ok(settings)
    }
}

impl Workspace {
    pub fn load(directory: &Path) -> Result<Self> {
        let output = cargo()
            .args(["metadata", "--format-version", "1", "--locked"])
            .current_dir(directory)
            .output()
            .context("cannot run cargo")?;
        ensure!(
            output.status.success(),
            "cargo cannot read the workspace in {}:\n{}",
            directory.display(),
            String::from_utf8_lossy(&output.stderr).trim()
        );
        let metadata: Metadata =
            serde_json::from_slice(&output.stdout).context("cargo metadata is unreadable")?;
        Self::from_metadata(metadata)
    }

    fn from_metadata(metadata: Metadata) -> Result<Self> {
        let lock_path = metadata.workspace_root.join("Cargo.lock");
        let lock = std::fs::read_to_string(&lock_path)
            .with_context(|| format!("cannot read {}", lock_path.display()))?;
        let lock: Lock = toml::from_str(&lock).context("Cargo.lock is unreadable")?;
        let nodes = metadata
            .resolve
            .context("cargo did not resolve the dependencies")?
            .nodes;
        let features: HashMap<&str, String> = nodes
            .iter()
            .map(|node| {
                let mut features = node.features.clone();
                features.sort();
                (node.id.as_str(), features.join(","))
            })
            .collect();
        let dependencies = nodes
            .iter()
            .map(|node| {
                let used = node
                    .deps
                    .iter()
                    .filter(|d| d.dep_kinds.iter().any(|k| k.kind.as_deref() != Some("dev")))
                    .map(|d| d.pkg.clone())
                    .collect();
                (node.id.clone(), used)
            })
            .collect();

        let mut packages = Vec::new();
        let mut external = HashMap::new();
        for raw in metadata.packages {
            let features = features.get(raw.id.as_str()).map_or("", String::as_str);
            if let Some(source) = &raw.source {
                let locked = lock.package.iter().find(|p| {
                    p.name == raw.name
                        && p.version == raw.version
                        && p.source.as_ref().is_some_and(|s| s == source)
                });
                let checksum = locked.and_then(|p| p.checksum.as_deref()).unwrap_or("-");
                let line = format!(
                    "{} {} {source} {checksum} features={features}",
                    raw.name, raw.version
                );
                external.insert(raw.id, line);
                continue;
            }
            let directory = raw
                .manifest_path
                .parent()
                .context("a manifest has no directory")?
                .to_owned();
            let settings = Settings::read(&raw.metadata)
                .with_context(|| format!("in {}", raw.manifest_path.display()))?;
            // Which build a proof is about is part of what the code hash covers.
            let proved = if settings.without_default_features {
                " proved-without-default-features"
            } else {
                ""
            };
            packages.push(Package {
                test_profile: settings.test_profile,
                member: metadata.workspace_members.contains(&raw.id),
                without_default_features: settings.without_default_features,
                summary: format!(
                    "{} local edition={} features={features}{proved}",
                    raw.name, raw.edition
                ),
                id: raw.id,
                name: raw.name,
                directory,
                targets: raw
                    .targets
                    .into_iter()
                    .map(|t| Target {
                        kind: target_kind(&t.kind),
                        name: t.name,
                        source: t.src_path,
                        doctest: t.doctest,
                    })
                    .collect(),
            });
        }
        packages.sort_by(|a, b| a.name.cmp(&b.name));
        let mut names = BTreeSet::new();
        for package in packages.iter().filter(|p| p.member) {
            if !names.insert(&package.name) {
                bail!("two workspace members are called {}", package.name);
            }
        }
        Ok(Self {
            root: metadata.workspace_root,
            target_directory: metadata.target_directory,
            packages,
            external,
            dependencies,
        })
    }

    /// Where this checkout may build.
    ///
    /// Cargo gives two checkouts of the same package the same file names. In a
    /// build directory that they share, one checkout can run the tests of the
    /// other. So a directory outside the workspace gets a part for each
    /// checkout.
    pub fn build_directory(&self) -> PathBuf {
        if self.target_directory.starts_with(&self.root) {
            return self.target_directory.clone();
        }
        let root = hashing::digest(self.root.as_os_str().as_encoded_bytes()).to_string();
        self.target_directory.join(format!("tv-{}", &root[..16]))
    }

    pub fn members(&self) -> impl Iterator<Item = &Package> {
        self.packages.iter().filter(|p| p.member)
    }

    pub fn package(&self, name: &str) -> Result<&Package> {
        self.members()
            .find(|p| p.name == name)
            .with_context(|| format!("there is no package {name} in the workspace"))
    }

    /// What `package` is built from: the indices of its local packages, itself
    /// included, and one line for every package, local or not.
    pub fn build_closure(&self, package: &Package) -> (Vec<usize>, Vec<String>) {
        let mut seen = BTreeMap::new();
        let mut queue = vec![package.id.as_str()];
        while let Some(id) = queue.pop() {
            let local = self.packages.iter().position(|p| p.id == id);
            if local.is_some_and(|i| self.packages[i].name == CONTRACT_CRATE && id != package.id)
                || seen.contains_key(id)
            {
                continue;
            }
            seen.insert(id, local);
            queue.extend(
                self.dependencies
                    .get(id)
                    .into_iter()
                    .flatten()
                    .map(String::as_str),
            );
        }
        let locals = seen.values().copied().flatten().collect();
        let lines = seen
            .iter()
            .map(|(id, local)| match local {
                Some(index) => self.packages[*index].summary.clone(),
                None => self
                    .external
                    .get(*id)
                    .cloned()
                    .unwrap_or_else(|| format!("unknown {id}")),
            })
            .collect();
        (locals, lines)
    }

    /// A path as shown to people and stored in the ledger.
    pub fn relative(&self, path: &Path) -> String {
        path.strip_prefix(&self.root)
            .unwrap_or(path)
            .display()
            .to_string()
    }
}

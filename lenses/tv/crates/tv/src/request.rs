//! What `tv` hands to `lean-check` and `kani-check`: one folder with a copy of
//! the source, the statements as Lean theorems, and the hash of every file.
//!
//! The checkers read no contract themselves. The scanner is the only reader, so
//! what a person signed and what a checker checks cannot drift apart.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use tv_ledger::hashing;
use tv_policy::Tier;
use tv_policy::lean::{self, Claim, UnitKind};

use crate::scan::{Scan, SpecNow};
use crate::workspace::{Package, Workspace};

pub const REQUEST: &str = "request.json";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Contract {
    pub id: String,
    pub theorem: String,
    pub item: String,
    pub source: String,
    pub statement_hash: String,
    pub code_hash: String,
}

/// A hand-written Lean file.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Unit {
    /// `definitions` or `model`.
    pub kind: String,
    /// The path of a definitions file, or Lean's name of the modelled function.
    pub name: String,
    pub module: String,
    /// Relative to the `lean` folder.
    pub file: String,
    pub sha256: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
    pub schema: u32,
    /// Which checkers can use the request: `lean`, `kani`.
    pub checks: Vec<String>,
    #[serde(rename = "crate")]
    pub package: String,
    /// The folder of the crate in `source`.
    pub crate_dir: String,
    /// Lean gets the crate without its default features.
    pub without_default_features: bool,
    pub namespace: String,
    pub module: String,
    pub source_sha256: String,
    pub spec_sha256: String,
    pub contracts: Vec<Contract>,
    pub units: Vec<Unit>,
}

impl Manifest {
    /// Lean's full name of a contract's theorem.
    pub fn theorem(&self, id: &str) -> String {
        format!("{}.{}", self.namespace, lean::theorem_name(id))
    }
}

/// Writes a request for `specs`, all of one package, into an empty folder.
pub fn write(
    workspace: &Workspace,
    scan: &Scan,
    package: &Package,
    specs: &[&SpecNow],
    directory: &Path,
) -> Result<Manifest> {
    let crate_dir = copy_source(workspace, package, &directory.join("source"))?;
    let proved: Vec<&SpecNow> = specs
        .iter()
        .copied()
        .filter(|s| s.spec.tier == Tier::T4)
        .collect();
    let mut checks = Vec::new();
    if !proved.is_empty() {
        checks.push("lean".to_owned());
    }
    if specs.iter().any(|s| s.spec.tier == Tier::T3) {
        checks.push("kani".to_owned());
    }

    let namespace = specs
        .first()
        .map(|s| s.crate_name.clone())
        .context("there is nothing to check")?;
    let library = lean::library_name(&namespace);
    let mut manifest = Manifest {
        schema: 1,
        checks,
        package: package.name.clone(),
        crate_dir,
        without_default_features: package.without_default_features,
        source_sha256: tree_hash(&directory.join("source"))?,
        spec_sha256: String::new(),
        contracts: Vec::new(),
        units: Vec::new(),
        namespace,
        module: library,
    };
    write_lean(scan, &proved, &directory.join("lean"), &mut manifest)?;
    for now in if proved.is_empty() { specs } else { &proved } {
        manifest.contracts.push(Contract {
            id: now.spec.id.clone(),
            theorem: lean::theorem_name(&now.spec.id),
            item: now.spec.item.clone(),
            source: now.spec.location.clone(),
            statement_hash: now.spec.statement.to_string(),
            code_hash: now.spec.code.to_string(),
        });
    }
    let json = serde_json::to_string_pretty(&manifest)?;
    std::fs::write(directory.join(REQUEST), json + "\n")?;
    Ok(manifest)
}

/// The specification and every hand-written file, as Lean compiles them.
fn write_lean(
    scan: &Scan,
    proved: &[&SpecNow],
    directory: &Path,
    manifest: &mut Manifest,
) -> Result<()> {
    std::fs::create_dir_all(directory)?;
    if proved.is_empty() {
        return Ok(());
    }
    let mut files: Vec<(UnitKind, &str, &str)> = scan
        .models
        .iter()
        .map(|m| (UnitKind::Model, m.model.name.as_str(), m.text.as_str()))
        .collect();
    for now in proved {
        if let Some(path) = &now.definitions
            && let Some((_, text)) = now.relies_on.iter().find(|(label, _)| label == path)
        {
            files.push((UnitKind::Definitions, path, text));
        }
    }
    files.sort_unstable();
    files.dedup();

    let mut modules = BTreeSet::new();
    let mut definitions = Vec::new();
    for (kind, name, text) in files {
        let module = lean::unit_module(kind, name);
        ensure!(
            modules.insert(module.clone()),
            "two definition files need more different names than {name}"
        );
        let text = lean::unit_file(kind, &manifest.module, &manifest.namespace, text);
        let file = format!("{}.lean", module.replace('.', "/"));
        let path = directory.join(&file);
        std::fs::create_dir_all(path.parent().unwrap_or(directory))?;
        std::fs::write(&path, &text)?;
        manifest.units.push(Unit {
            kind: kind.as_str().to_owned(),
            name: name.to_owned(),
            sha256: hashing::digest(text.as_bytes()).to_string(),
            module: format!("{}.{module}", manifest.module),
            file,
        });
        if kind == UnitKind::Definitions {
            definitions.push(module);
        }
    }
    let claims: Vec<Claim<'_>> = proved
        .iter()
        .map(|now| Claim {
            id: &now.spec.id,
            promise: &now.promise,
            statement: &now.statement,
        })
        .collect();
    let text = lean::specification(&manifest.module, &manifest.namespace, &definitions, &claims);
    std::fs::write(directory.join("Spec.lean"), &text)?;
    manifest.spec_sha256 = hashing::digest(text.as_bytes()).to_string();
    Ok(())
}

/// Copies every local package that Cargo needs, with the layout they have now,
/// and returns the crate's folder in the copy.
fn copy_source(workspace: &Workspace, package: &Package, target: &Path) -> Result<String> {
    // Cargo also reads the manifest of the workspace that a path dependency
    // belongs to.
    let mut files = BTreeSet::new();
    let mut roots = BTreeSet::from([workspace.root.clone()]);
    for local in &workspace.packages {
        collect(&local.directory, &mut files)?;
        roots.extend(
            local
                .directory
                .ancestors()
                .find(|d| is_workspace_root(d))
                .map(Path::to_owned),
        );
    }
    for root in &roots {
        for name in [
            "Cargo.toml",
            "Cargo.lock",
            ".cargo/config.toml",
            ".cargo/config",
        ] {
            let path = root.join(name);
            if path.is_file() {
                files.insert(path);
            }
        }
    }
    let mut common = workspace.root.clone();
    for file in &files {
        while !file.starts_with(&common) {
            ensure!(common.pop(), "the packages share no folder");
        }
    }
    for file in &files {
        let copy = target.join(file.strip_prefix(&common)?);
        std::fs::create_dir_all(copy.parent().context("a file has no folder")?)?;
        std::fs::copy(file, &copy).with_context(|| format!("cannot copy {}", file.display()))?;
    }
    let crate_dir = package.directory.strip_prefix(&common)?;
    let crate_dir = crate_dir.to_str().context("a path is not UTF-8")?;
    Ok(if crate_dir.is_empty() { "." } else { crate_dir }.to_owned())
}

fn is_workspace_root(directory: &Path) -> bool {
    std::fs::read_to_string(directory.join("Cargo.toml"))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|manifest| manifest.contains_key("workspace"))
}

/// All files below a folder, without build output and version control.
fn collect(directory: &Path, files: &mut BTreeSet<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(directory)
        .with_context(|| format!("cannot read {}", directory.display()))?
    {
        let path = entry?.path();
        if path.is_dir() {
            let build_output = path.join("CACHEDIR.TAG").is_file();
            if !build_output && !path.ends_with(".git") && !path.is_symlink() {
                collect(&path, files)?;
            }
        } else if path.is_file() {
            files.insert(path);
        }
    }
    Ok(())
}

/// One hash for a folder of source. The checkers compute the same one with
/// `find -type f | sort | xargs sha256sum | sha256sum`.
pub fn tree_hash(directory: &Path) -> Result<String> {
    let mut files = BTreeSet::new();
    collect(directory, &mut files)?;
    let mut lines = Vec::new();
    for file in &files {
        let name = file.strip_prefix(directory)?;
        let name = name.to_str().context("a file name is not UTF-8")?;
        ensure!(
            !name.contains(['\n', '\\', '\r']),
            "{name:?} is not a file name that can be hashed"
        );
        lines.push((format!("./{name}"), hashing::digest(&std::fs::read(file)?)));
    }
    // By bytes of the whole path, as `sort` does, not folder by folder.
    lines.sort();
    let text: String = lines
        .iter()
        .map(|(name, digest)| format!("{digest}  {name}\n"))
        .collect();
    Ok(hashing::digest(text.as_bytes()).to_string())
}

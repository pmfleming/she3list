//! The complete lock an approved system was built from. A sudo-authorized
//! rebuild records it at approval: remote inputs exactly as approved, and every
//! local project pinned to the immutable store copy that rebuild deployed.
//!
//! The passwordless Update builds only from this record plus newer remote
//! inputs, so no user-writable checkout reaches a root build without a rebuild:
//! local project nodes must name store paths, which are content-addressed and
//! cannot change after the authorized rebuild added them.
use crate::{config::Config, fs, process::Runner, upstream};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::path::{Path, PathBuf};

/// Locks kept for rollback of a recent transaction; older ones are retired.
const KEEP: usize = 3;

pub fn directory(config: &Config) -> PathBuf {
    config.state_directory.join("deployed")
}

fn store_path(path: &str) -> bool {
    path.strip_prefix("/nix/store/").is_some_and(|name| {
        !name.is_empty()
            && !name.contains('/')
            && name.len() > 33
            && name.as_bytes()[32] == b'-'
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"+-._?=".contains(&c))
    })
}

fn root_locked<'a>(lock: &'a Value, input: &str) -> Option<&'a Value> {
    let root = lock["root"].as_str()?;
    let node = lock["nodes"][root]["inputs"][input].as_str()?;
    Some(&lock["nodes"][node]["locked"])
}

/// The local store copies a deployed lock references, after checking that its
/// remote root inputs are exactly the approved ones and that nothing in it
/// refers to a mutable local path.
pub fn validate(deployed: &Value, approved: &Value) -> Result<Vec<String>> {
    ensure!(deployed["version"] == 7, "unsupported deployed lock");
    let nodes = deployed["nodes"]
        .as_object()
        .context("deployed lock has no nodes")?;
    let mut paths: Vec<String> = Vec::new();
    for (name, node) in nodes {
        // Nix evaluates `locked`; `original` only repeats what flake.nix declares.
        let locked = &node["locked"];
        if name == deployed["root"].as_str().unwrap_or_default() && locked.is_null() {
            continue;
        }
        if let Some(path) = immutable_source(name, locked)?
            && !paths.iter().any(|p| p == path)
        {
            paths.push(path.to_owned());
        }
    }
    root_inputs_approved(deployed, approved)?;
    Ok(paths)
}

/// A node's store copy when it is local; remote nodes must be content-hashed
/// and fetched over a supported immutable protocol.
fn immutable_source<'a>(name: &str, locked: &'a Value) -> Result<Option<&'a str>> {
    ensure!(
        locked["narHash"]
            .as_str()
            .is_some_and(|hash| hash.starts_with("sha256-")),
        "deployed lock node {name} has no content hash"
    );
    match locked["type"].as_str() {
        Some("path") => {
            let path = locked["path"].as_str().unwrap_or_default();
            ensure!(
                store_path(path),
                "deployed lock node {name} is not an immutable store copy"
            );
            Ok(Some(path))
        }
        Some("github" | "gitlab" | "sourcehut") => Ok(None),
        Some("git" | "tarball" | "file")
            if locked["url"]
                .as_str()
                .is_some_and(|url| url.starts_with("https://")) =>
        {
            Ok(None)
        }
        _ => bail!("deployed lock node {name} is not a supported remote or immutable local source"),
    }
}

/// Approved root inputs are unchanged; any other root input is a local copy.
fn root_inputs_approved(deployed: &Value, approved: &Value) -> Result<()> {
    let root = deployed["root"]
        .as_str()
        .context("deployed lock has no root")?;
    let inputs = deployed["nodes"][root]["inputs"]
        .as_object()
        .context("deployed lock has no root inputs")?;
    let approved_root = approved["root"]
        .as_str()
        .context("approved lock has no root")?;
    let approved_inputs = approved["nodes"][approved_root]["inputs"]
        .as_object()
        .context("approved lock has no root inputs")?;
    for (name, reference) in approved_inputs {
        ensure!(
            !reference.is_string() || root_locked(deployed, name) == root_locked(approved, name),
            "deployed input {name} differs from the approved lock"
        );
    }
    for (name, reference) in inputs {
        if approved_inputs.contains_key(name) || !reference.is_string() {
            continue;
        }
        let locked = root_locked(deployed, name).context("deployed input has no node")?;
        ensure!(
            locked["type"] == "path",
            "deployed input {name} is neither approved nor a deployed local copy"
        );
    }
    Ok(())
}

/// Keep `bytes` (validated against the approved live lock) and GC-root every
/// store copy it names. Returns its hash for the approval record.
pub async fn record(
    config: &Config,
    runner: &Runner,
    bytes: &[u8],
    approved: &[u8],
) -> Result<String> {
    let deployed: Value = serde_json::from_slice(bytes)?;
    let paths = validate(&deployed, &serde_json::from_slice(approved)?)?;
    let hash = fs::hash(bytes);
    let directory = directory(config);
    let roots = directory.join("roots");
    fs::private_directory(&roots)?;
    for (index, path) in paths.iter().enumerate() {
        let root = roots.join(format!("{}-{index}", &hash[..16]));
        crate::nix_cli::add_root(runner, &root, Path::new(path)).await?;
    }
    fs::atomic_write(&directory.join(format!("{hash}.lock")), bytes, 0o644)?;
    let approved =
        crate::transaction::read_approval(config)?.and_then(|approval| approval.deployed_lock);
    retire(&directory, &hash, approved.as_deref())?;
    Ok(hash)
}

/// Retire all but the newest locks (always keeping `current`) and their roots.
fn retire(directory: &Path, current: &str, approved: Option<&str>) -> Result<()> {
    let mut locks: Vec<(std::time::SystemTime, String)> = std::fs::read_dir(directory)?
        .filter_map(|entry| entry.ok())
        .filter_map(|entry| {
            let name = entry
                .file_name()
                .to_str()?
                .strip_suffix(".lock")?
                .to_owned();
            Some((entry.metadata().ok()?.modified().ok()?, name))
        })
        .collect();
    locks.sort_by_key(|lock| std::cmp::Reverse(lock.0));
    let kept: Vec<String> = locks
        .iter()
        .map(|(_, name)| name.clone())
        .filter(|name| name != current && Some(name.as_str()) != approved)
        .take(KEEP - 1 - usize::from(approved.is_some_and(|hash| hash != current)))
        .chain([current.to_owned()])
        .chain(
            approved
                .filter(|hash| {
                    hash.len() == 64 && hash.bytes().all(|byte| byte.is_ascii_hexdigit())
                })
                .map(str::to_owned),
        )
        .collect();
    for (_, name) in &locks {
        if !kept.contains(name) {
            fs::remove(&directory.join(format!("{name}.lock")))?;
        }
    }
    for entry in std::fs::read_dir(directory.join("roots"))?.filter_map(|e| e.ok()) {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !kept.iter().any(|lock| name.starts_with(&lock[..16])) {
            fs::remove(&entry.path())?;
        }
    }
    Ok(())
}

pub fn load(config: &Config, hash: &str) -> Result<Vec<u8>> {
    ensure!(
        hash.len() == 64 && hash.bytes().all(|b| b.is_ascii_hexdigit()),
        "invalid deployed lock identity"
    );
    let bytes = fs::read_bounded(
        &directory(config).join(format!("{hash}.lock")),
        4 * 1024 * 1024,
        "deployed lock too large",
    )
    .context("the deployed sources of this system were not recorded; rebuild once")?;
    ensure!(fs::hash(&bytes) == hash, "deployed lock changed on disk");
    Ok(bytes)
}

/// Move every named remote root input of both the deployed (build) lock and
/// the live (approved) lock to its observed eligible revision.
pub fn advance(
    deployed: &mut Value,
    live: &mut Value,
    inputs: &[(String, upstream::Observation)],
) -> Result<()> {
    for (name, observation) in inputs {
        upstream::advance(deployed, name, observation)?;
        upstream::advance(live, name, observation)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::validate;
    use serde_json::json;

    fn approved() -> serde_json::Value {
        json!({"version":7,"root":"root","nodes":{"root":{"inputs":{"nixpkgs":"nixpkgs"}},
            "nixpkgs":{"original":{"type":"github","owner":"NixOS","repo":"nixpkgs","ref":"nixos-26.05"},
                "locked":{"type":"github","owner":"NixOS","repo":"nixpkgs","rev":"a","narHash":"sha256-a"}}}})
    }
    fn deployed() -> serde_json::Value {
        let mut lock = approved();
        lock["nodes"]["root"]["inputs"]["shelllist"] = json!("shelllist");
        lock["nodes"]["shelllist"] = json!({"original":{"type":"git","url":"file:///home/u/Projects/shelllist"},
            "locked":{"type":"path","path":"/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-source","narHash":"sha256-x"}});
        lock
    }

    #[test]
    fn only_approved_remote_inputs_and_immutable_local_copies_are_accepted() {
        assert_eq!(
            validate(&deployed(), &approved()).unwrap(),
            ["/nix/store/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa-source"]
        );
        let mut checkout = deployed();
        checkout["nodes"]["shelllist"]["locked"] =
            json!({"type":"path","path":"/home/u/Projects/shelllist"});
        assert!(validate(&checkout, &approved()).is_err());
        let mut git = deployed();
        git["nodes"]["shelllist"]["locked"] =
            json!({"type":"git","url":"file:///home/u/Projects/shelllist"});
        assert!(validate(&git, &approved()).is_err());
        let mut moved = deployed();
        moved["nodes"]["nixpkgs"]["locked"]["rev"] = json!("b");
        assert!(validate(&moved, &approved()).is_err());
        let mut extra = deployed();
        extra["nodes"]["root"]["inputs"]["evil"] = json!("evil");
        extra["nodes"]["evil"] =
            json!({"original":{"type":"github"},"locked":{"type":"github","owner":"x","repo":"y"}});
        assert!(validate(&extra, &approved()).is_err());
        let mut escape = deployed();
        escape["nodes"]["shelllist"]["locked"]["path"] = json!("/nix/store/../etc");
        assert!(validate(&escape, &approved()).is_err());
    }
}

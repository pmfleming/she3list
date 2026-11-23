//! Bounded local reads only; status never resolves/fetches a remote flake.
use crate::{config::Config, fs};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use shelllist_update_status::inputs::{InputPolicy, InputVersions, LockedInput};

/// Local worktrees are not remote package revisions; local-build captures them.
fn local(original: &Value) -> bool {
    original["type"] == "path"
        || original["url"]
            .as_str()
            .is_some_and(|url| url.starts_with("file:") || url.starts_with("git+file:"))
}
fn input_policy(name: &str, original: &Value, manual: &[String]) -> InputPolicy {
    if manual.iter().any(|m| m == name) {
        InputPolicy::Manual
    } else if original["rev"].is_string() {
        InputPolicy::FixedRevision
    } else {
        InputPolicy::Delayed
    }
}
/// Absent (null) or the expected type; anything else is malformed evidence.
fn optional<T>(value: &Value, read: fn(&Value) -> Option<T>, error: &str) -> Result<Option<T>> {
    if value.is_null() {
        return Ok(None);
    }
    read(value).context(error.to_owned()).map(Some)
}
fn text(value: &Value) -> Option<String> {
    value.as_str().map(str::to_owned)
}

fn locked_inputs(lock: &Value, manual: &[String]) -> Result<Vec<LockedInput>> {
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
    let mut result = Vec::new();
    // Follows references (arrays) own no independent pin.
    for (name, node) in inputs.iter().filter(|(_, node)| !node.is_array()) {
        let node = nodes
            .get(node.as_str().context("Invalid input reference")?)
            .context("Missing input node")?;
        let (original, locked) = (&node["original"], &node["locked"]);
        ensure!(
            original.is_object() && locked.is_object(),
            "Missing input lock metadata"
        );
        if local(original) {
            continue;
        }
        result.push(LockedInput {
            name: name.clone(),
            reference: optional(&original["ref"], text, "Invalid lock text")?,
            revision: optional(&locked["rev"], text, "Invalid lock text")?,
            revision_at: optional(
                &locked["lastModified"],
                Value::as_u64,
                "Invalid revision timestamp",
            )?,
            policy: input_policy(name, original, manual),
        });
    }
    Ok(result)
}

/// The retired input queue is never reported: base-input ages live in the
/// availability ledger (`upstream`) and `queue` stays empty for old readers.
pub(super) fn report(config: &Config) -> InputVersions {
    let mut result = InputVersions::default();
    let read = || -> Result<Vec<LockedInput>> {
        let bytes = fs::read_bounded(
            &config.flake_directory.join("flake.lock"),
            1024 * 1024,
            "Configuration lock too large",
        )?;
        locked_inputs(&serde_json::from_slice(&bytes)?, &config.manual_inputs)
    };
    let error_text = |error: anyhow::Error| format!("{error:#}").chars().take(120).collect();
    match read() {
        Ok(inputs) => {
            result.available = true;
            result.inputs = inputs;
        }
        Err(error) => result.error = Some(error_text(error)),
    }
    if !result.valid() {
        return InputVersions {
            error: Some("Invalid configuration input evidence".into()),
            ..Default::default()
        };
    }
    result
}

#[cfg(test)]
mod tests {
    use super::{InputPolicy, Result, report};
    use serde_json::json;
    #[test]
    fn reports_lock_policy_without_fetching_claiming_deployment_or_a_queue() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut config = crate::test_config::config(temp.path());
        config.manual_inputs.push("manual".into());
        let lock = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{
            "nixpkgs-unstable":"unstable", "nixpkgs":"stable", "manual":"manual", "fixed":"fixed",
            "local":"local", "alias":["nixpkgs"]}},
            "unstable":{"original":{"ref":"nixpkgs-unstable"},"locked":{"rev":"old","lastModified":100}},
            "stable":{"original":{"ref":"nixos-26.05"},"locked":{"rev":"stable"}},
            "manual":{"original":{},"locked":{"rev":"manual"}},
            "fixed":{"original":{"rev":"fixed"},"locked":{"rev":"fixed"}},
            "local":{"original":{"type":"git","url":"file:///local"},"locked":{"rev":"local"}}}});
        std::fs::create_dir_all(&config.flake_directory)?;
        std::fs::create_dir_all(config.state_directory.join("delayed"))?;
        let bytes = serde_json::to_vec(&lock)?;
        std::fs::write(config.flake_directory.join("flake.lock"), &bytes)?;
        // A queue left by the retired scheduled lane is not reported.
        std::fs::write(
            config.state_directory.join("delayed/queue.json"),
            serde_json::to_vec(&json!({"revision":"r", "first_seen":200, "base":bytes}))?,
        )?;
        let report = report(&config);
        assert!(report.valid() && report.available);
        assert!(report.queue.is_none() && report.queue_error.is_none());
        assert_eq!(report.inputs.len(), 4);
        let policy = |name| {
            report
                .inputs
                .iter()
                .find(|i| i.name == name)
                .unwrap()
                .policy
        };
        assert_eq!(policy("fixed"), InputPolicy::FixedRevision);
        assert_eq!(policy("manual"), InputPolicy::Manual);
        // Every remote input now waits; none is refreshed at build time.
        assert_eq!(policy("nixpkgs-unstable"), InputPolicy::Delayed);
        assert_eq!(policy("nixpkgs"), InputPolicy::Delayed);
        std::fs::write(config.flake_directory.join("flake.lock"), "broken")?;
        let report = super::report(&config);
        assert!(!report.available && report.error.is_some() && report.inputs.is_empty());
        Ok(())
    }
}

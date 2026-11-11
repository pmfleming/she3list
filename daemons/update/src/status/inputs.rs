//! Bounded local reads only; status never resolves/fetches a remote flake.
use crate::{
    config::Config,
    fs,
    source::{MANAGED, locks_match},
};
use anyhow::{Context, Result, ensure};
use serde::Deserialize;
use serde_json::Value;
use shelllist_update_status::inputs::{InputPolicy, InputQueue, InputVersions, LockedInput};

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
    for (name, node) in inputs {
        // Follows references own no independent pin. Local worktrees are not
        // remote package revisions and are captured separately by local-build.
        if node.is_array() {
            continue;
        }
        let node = nodes
            .get(node.as_str().context("Invalid input reference")?)
            .context("Missing input node")?;
        let original = &node["original"];
        let locked = &node["locked"];
        ensure!(
            original.is_object() && locked.is_object(),
            "Missing input lock metadata"
        );
        let local = original["type"] == "path"
            || original["url"]
                .as_str()
                .is_some_and(|url| url.starts_with("file:") || url.starts_with("git+file:"));
        if local {
            continue;
        }
        let string = |value: &Value| -> Result<Option<String>> {
            if value.is_null() {
                Ok(None)
            } else {
                Ok(Some(value.as_str().context("Invalid lock text")?.into()))
            }
        };
        let policy = if manual.contains(name) {
            InputPolicy::Manual
        } else if original["rev"].is_string() {
            InputPolicy::FixedRevision
        } else if name == MANAGED {
            InputPolicy::AtBuild
        } else {
            InputPolicy::Delayed
        };
        result.push(LockedInput {
            name: name.clone(),
            reference: string(&original["ref"])?,
            revision: string(&locked["rev"])?,
            revision_at: if locked["lastModified"].is_null() {
                None
            } else {
                Some(
                    locked["lastModified"]
                        .as_u64()
                        .context("Invalid revision timestamp")?,
                )
            },
            policy,
        });
    }
    Ok(result)
}

#[derive(Deserialize)]
struct Queue {
    revision: String,
    first_seen: u64,
    base: Vec<u8>,
}

fn queue(config: &Config, live: &[u8], revision: Option<&str>) -> Result<Option<InputQueue>> {
    let path = config.state_directory.join("delayed/queue.json");
    if fs::optional_metadata(&path)?.is_none() {
        return Ok(None);
    }
    let queue: Queue =
        serde_json::from_slice(&fs::read_bounded(&path, 1024 * 1024, "Queue too large")?)?;
    let observation = InputQueue {
        first_seen: queue.first_seen,
        eligible_at: queue
            .first_seen
            .checked_add(config.delay_seconds)
            .context("Invalid queue deadline")?,
        configuration_matches: revision
            .map(|revision| revision == queue.revision && locks_match(&queue.base, live)),
    };
    ensure!(observation.valid(), "Invalid queue timestamps");
    Ok(Some(observation))
}

pub(super) fn report(config: &Config, revision: Option<&str>) -> InputVersions {
    let mut result = InputVersions::default();
    let read = || -> Result<(Vec<LockedInput>, Vec<u8>)> {
        let bytes = fs::read_bounded(
            &config.flake_directory.join("flake.lock"),
            1024 * 1024,
            "Configuration lock too large",
        )?;
        Ok((
            locked_inputs(&serde_json::from_slice(&bytes)?, &config.manual_inputs)?,
            bytes,
        ))
    };
    let error_text = |error: anyhow::Error| format!("{error:#}").chars().take(120).collect();
    match read() {
        Ok((inputs, bytes)) => {
            result.available = true;
            result.inputs = inputs;
            match queue(config, &bytes, revision) {
                Ok(queue) => result.queue = queue,
                Err(error) => result.queue_error = Some(error_text(error)),
            }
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
    use super::*;
    use serde_json::json;
    #[test]
    fn reports_lock_policy_and_queue_without_fetching_or_claiming_deployment() -> Result<()> {
        let temp = tempfile::tempdir()?;
        let mut config = crate::test_config::config(temp.path());
        config.manual_inputs.push("manual".into());
        let mut lock = json!({"version":7,"root":"root","nodes":{"root":{"inputs":{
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
        std::fs::write(
            config.state_directory.join("delayed/queue.json"),
            serde_json::to_vec(&json!({
            "revision":"config-rev", "first_seen":200, "base":bytes}))?,
        )?;
        let report = report(&config, Some("config-rev"));
        assert!(report.valid() && report.available);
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
        assert_eq!(policy("nixpkgs-unstable"), InputPolicy::AtBuild);
        assert_eq!(policy("nixpkgs"), InputPolicy::Delayed);
        let q = report.queue.unwrap();
        assert_eq!(q.eligible_at, 200 + config.delay_seconds);
        assert_eq!(q.configuration_matches, Some(true));
        assert_eq!(
            super::report(&config, Some("changed"))
                .queue
                .unwrap()
                .configuration_matches,
            Some(false)
        );
        assert_eq!(
            super::report(&config, None)
                .queue
                .unwrap()
                .configuration_matches,
            None
        );
        lock["nodes"]["stable"]["locked"]["rev"] = json!("changed");
        std::fs::write(
            config.flake_directory.join("flake.lock"),
            serde_json::to_vec(&lock)?,
        )?;
        assert_eq!(
            super::report(&config, Some("config-rev"))
                .queue
                .unwrap()
                .configuration_matches,
            Some(false)
        );
        std::fs::write(config.state_directory.join("delayed/queue.json"), "broken")?;
        let report = super::report(&config, None);
        assert!(report.available && report.queue.is_none() && report.queue_error.is_some());
        std::fs::write(config.flake_directory.join("flake.lock"), "broken")?;
        let report = super::report(&config, None);
        assert!(!report.available && report.error.is_some() && report.inputs.is_empty());
        Ok(())
    }
}

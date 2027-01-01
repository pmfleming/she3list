//! Bounded local reads only; status never resolves/fetches a remote flake.
use crate::{config::Config, upstream};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use update_api::overview::{InputPolicy, Inputs, LockedInput};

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
    let (nodes, inputs) = upstream::lock_roots(lock)?;
    let mut result = Vec::new();
    // Follows references (arrays) own no independent pin.
    for (name, node) in inputs.iter().filter(|(_, node)| !node.is_array()) {
        let node = node.as_str().context("Invalid input reference")?;
        let (original, locked) = upstream::input_node(nodes, node)?;
        if upstream::local_source(original) {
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

fn field(value: &Option<String>, most: usize) -> bool {
    value
        .as_ref()
        .is_none_or(|it| !it.is_empty() && it.len() <= most && !it.chars().any(char::is_control))
}
fn proper(input: &LockedInput) -> bool {
    field(&Some(input.name.clone()), 160)
        && field(&input.reference, 512)
        && field(&input.revision, 160)
        && input
            .revision_at
            .is_none_or(|at| super::known(at).is_some())
}
/// How old a base input is stands in the availability ledger (`upstream`).
pub(super) fn report(config: &Config) -> Inputs {
    let read = || -> Result<Vec<LockedInput>> {
        let inputs = locked_inputs(&upstream::live_lock(config)?, &config.manual_inputs)?;
        ensure!(
            inputs.iter().all(proper),
            "Invalid configuration input evidence"
        );
        Ok(inputs)
    };
    match read() {
        Ok(inputs) => Inputs::Known(inputs),
        Err(error) => Inputs::Unknown {
            why: super::brief(&error),
        },
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_macros,
    reason = "flake.lock is JSON, as Nix writes it"
)]
mod tests {
    use super::{InputPolicy, Inputs, Result, report};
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
        let Inputs::Known(inputs) = report(&config) else {
            panic!("the lock is readable");
        };
        assert_eq!(inputs.len(), 4);
        let policy = |name| inputs.iter().find(|i| i.name == name).unwrap().policy;
        assert_eq!(policy("fixed"), InputPolicy::FixedRevision);
        assert_eq!(policy("manual"), InputPolicy::Manual);
        // Every remote input now waits; none is refreshed at build time.
        assert_eq!(policy("nixpkgs-unstable"), InputPolicy::Delayed);
        assert_eq!(policy("nixpkgs"), InputPolicy::Delayed);
        std::fs::write(config.flake_directory.join("flake.lock"), "broken")?;
        assert!(matches!(report(&config), Inputs::Unknown { .. }));
        Ok(())
    }
}

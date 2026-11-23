//! Fixed "run now" actions. The session asks systemd to start existing system
//! units; polkit (`nix/session-module.nix`) authorizes exactly these unit names
//! and only the `start` verb. No caller-supplied unit, command or argument is
//! passed through: requests name an action and, for retry, a known tool.
//!
//! The units keep their own sandboxing, locks, deadlines and journal, and the
//! worker publishes progress through the ordinary job/history observations.
use anyhow::{Context, Result, bail, ensure};
use serde::Deserialize;
use serde_json::{Value, json};

/// Actions without arguments and the unit each one starts.
pub const UNITS: [(&str, &str); 4] = [
    ("check-system", "nixos-update-check-all.service"),
    ("check-ai-tools", "nixos-ai-tools-check.service"),
    (
        "check-applications",
        "nixos-update-application-releases.service",
    ),
    ("check-packages", "nixos-package-availability.service"),
];
/// `retry-tool` starts `nixos-ai-tools-retry@TOOL.service` for these tools only.
/// Kept equal to the worker's `vendor::Tool::ALL` by a test.
pub const TOOLS: [&str; 5] = ["claude", "codex", "antigravity", "pi", "t3"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    action: String,
    #[serde(default)]
    tool: Option<String>,
}

/// Validate a request into `(action, unit)` without any effect.
pub fn unit(params: Value) -> Result<(String, String)> {
    let request: Request = serde_json::from_value(params).context("Invalid update action")?;
    if request.action == "retry-tool" {
        let tool = request.tool.context("Retry needs a tool")?;
        ensure!(TOOLS.contains(&tool.as_str()), "Unknown AI tool");
        return Ok((
            request.action,
            format!("nixos-ai-tools-retry@{tool}.service"),
        ));
    }
    ensure!(request.tool.is_none(), "Only retry-tool takes a tool");
    match UNITS.iter().find(|(name, _)| *name == request.action) {
        Some((_, unit)) => Ok((request.action, (*unit).into())),
        None => bail!("Unsupported update action"),
    }
}

pub async fn run(params: Value) -> Result<Value> {
    let (action, unit) = unit(params)?;
    let start = async {
        let connection = zbus::Connection::system().await?;
        let proxy = zbus::Proxy::new(
            &connection,
            "org.freedesktop.systemd1",
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await?;
        // "fail": never replace or cancel a conflicting queued job.
        let job: zbus::zvariant::OwnedObjectPath = proxy
            .call("StartUnit", &(unit.as_str(), "fail"))
            .await
            .map_err(|error| describe(&unit, error))?;
        Ok::<_, anyhow::Error>(job)
    };
    let job = tokio::time::timeout(std::time::Duration::from_secs(3), start)
        .await
        .context("Starting the update action timed out")??;
    tracing::info!(%action, %unit, "update action started");
    Ok(json!({"action": {"name": action, "unit": unit, "job": job.as_str()}}))
}

fn describe(unit: &str, error: zbus::Error) -> anyhow::Error {
    if let zbus::Error::MethodError(name, message, _) = &error {
        let name = name.as_str();
        if name.ends_with("AccessDenied") || name.ends_with("InteractiveAuthorizationRequired") {
            return anyhow::anyhow!(
                "Not authorized to start {unit}; deploy update-daemon's session polkit rule"
            );
        }
        if name.ends_with("NoSuchUnit") {
            return anyhow::anyhow!("{unit} is not installed on this system");
        }
        return anyhow::anyhow!(
            "systemd refused {unit}: {}",
            message.as_deref().unwrap_or(name)
        );
    }
    anyhow::Error::new(error).context(format!("Start {unit}"))
}

#[cfg(test)]
mod tests {
    use super::{TOOLS, UNITS, unit};
    use serde_json::json;

    #[test]
    fn actions_map_only_to_fixed_units_and_known_tools() {
        assert_eq!(
            unit(json!({"action":"check-ai-tools"})).unwrap().1,
            "nixos-ai-tools-check.service"
        );
        assert_eq!(
            unit(json!({"action":"retry-tool","tool":"codex"}))
                .unwrap()
                .1,
            "nixos-ai-tools-retry@codex.service"
        );
        for invalid in [
            json!({"action":"apply-delayed"}),
            json!({"action":"retry-tool"}),
            json!({"action":"retry-tool","tool":"../x"}),
            json!({"action":"retry-tool","tool":"codex.service"}),
            json!({"action":"check-system","tool":"codex"}),
            json!({"action":"check-system","unit":"sshd.service"}),
            json!({"unit":"nixos-update-check-all.service"}),
            json!(null),
        ] {
            assert!(unit(invalid.clone()).is_err(), "{invalid}");
        }
    }

    #[test]
    fn tool_list_matches_the_worker_and_polkit_authorizes_the_same_units() {
        let worker: Vec<_> = update_worker::vendor::Tool::ALL
            .iter()
            .map(|tool| tool.name())
            .collect();
        assert_eq!(worker, TOOLS);
        let module = include_str!("../../../nix/session-module.nix");
        for (_, unit) in UNITS {
            assert!(
                module.contains(&format!("\"{unit}\"")),
                "{unit} not in polkit rule"
            );
        }
        for tool in TOOLS {
            assert!(
                module.contains(&format!("\"{tool}\"")),
                "{tool} not in polkit rule"
            );
        }
        let tools = include_str!("../../../nix/tool-updates.nix");
        assert!(tools.contains("\"nixos-ai-tools-retry@\""));
        assert!(tools.contains("nixos-ai-tools-check ="));
        // A check never builds: the AI-tool unit that activates is not a check.
        assert!(!module.contains("nixos-ai-tools-update.service"));
    }

    #[test]
    fn the_only_update_timer_is_the_check_only_daily_check() {
        let system = include_str!("../../../nix/system-updates.nix");
        let tools = include_str!("../../../nix/tool-updates.nix");
        assert!(
            !tools.contains("systemd.timers") && !tools.contains("systemdLib.timer"),
            "AI tools have no timer"
        );
        let timers: Vec<_> = system
            .lines()
            .filter_map(|line| line.trim().strip_prefix("timers."))
            .collect();
        assert_eq!(timers.len(), 1, "{timers:?}");
        assert!(timers[0].starts_with("nixos-update-check ="));
        assert_eq!(system.matches("systemdLib.timer").count(), 1);
        for removed in [
            "run-delayed",
            "catch-up-delayed",
            "check-delayed",
            "OnUnitActiveSec",
        ] {
            assert!(!system.contains(removed), "{removed}");
        }
        // The timer's unit checks first, then only observes.
        assert!(system.contains("update-worker check-due"));
        assert!(system.contains("bin/ai-tools check\""));
        assert!(system.contains("bin/update-worker check\""));
    }
}

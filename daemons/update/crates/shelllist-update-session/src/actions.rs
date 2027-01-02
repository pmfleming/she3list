//! Send validated actions to the root-owned system socket.
use anyhow::{Context, Result, bail, ensure};
use serde_json::{Value, json};
use shelllist_update_status::actions::{RESPONSE_LIMIT, Reply, SOCKET, unit};
use tokio::net::UnixStream;

pub async fn run(params: Value) -> Result<Value> {
    let (action, unit) = unit(params.clone()).map_err(anyhow::Error::msg)?;
    let request = serde_json::to_vec(&params)?;
    let reply = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        let mut stream = UnixStream::connect(SOCKET)
            .await
            .context("Cannot access the update action socket; check that it is installed and your session is in wheel")?;
        ensure!(stream.peer_cred()?.uid() == 0, "The update action socket is not owned by root");
        let bytes = crate::worker::exchange(&mut stream, &request, RESPONSE_LIMIT, "Update action reply is too large").await?;
        serde_json::from_slice::<Reply>(&bytes).context("Invalid update action reply")
    })
    .await
    .context("The update action request timed out")??;
    if let Some(error) = reply.error {
        bail!("{error}");
    }
    tracing::info!(%action, ?unit, "update action accepted");
    Ok(json!({"action": {"name": action, "unit": unit}}))
}

#[cfg(test)]
mod tests {
    use serde_json::json;
    use shelllist_update_status::actions::{SOCKET, UNITS, UPDATE_TEMPLATE, unit};

    #[test]
    fn actions_map_only_to_fixed_units() {
        assert_eq!(
            unit(json!({"action":"check-ai-tools"}))
                .unwrap()
                .1
                .as_deref(),
            Some("nixos-ai-tools-check.service")
        );
        assert_eq!(
            unit(json!({"action":"update","plan":"0123456789abcdef"}))
                .unwrap()
                .1
                .as_deref(),
            Some("nixos-update-apply@0123456789abcdef.service")
        );
        assert_eq!(unit(json!({"action":"reboot"})).unwrap().1, None);
        assert_eq!(
            unit(json!({"action":"recover"})).unwrap().1.as_deref(),
            Some("nixos-update-recover.service")
        );
        for invalid in [
            json!({"action":"update"}),
            json!({"action":"update","plan":"0123456789ABCDEF"}),
            json!({"action":"update","plan":"0123456789abcdef0"}),
            json!({"action":"update","plan":"../../etc/passwd"}),
            json!({"action":"update","plan":"0123456789abcde\n"}),
            json!({"action":"update","plan":"0123456789abcdef","tool":"codex"}),
            json!({"action":"reboot","plan":"0123456789abcdef"}),
            json!({"action":"recover","plan":"0123456789abcdef"}),
            json!({"action":"recover","tool":"codex"}),
            json!({"action":"retry-tool","tool":"codex","plan":"0123456789abcdef"}),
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
    fn the_socket_is_wheel_only_and_its_fixed_units_are_installed() {
        let module = include_str!("../../../nix/session-module.nix");
        assert!(module.contains(SOCKET));
        assert!(module.contains("SocketGroup = \"wheel\""));
        assert!(module.contains("SocketMode = \"0660\""));
        assert!(module.contains("update-worker action-service"));
        assert!(!module.contains("org.freedesktop.systemd1.manage-units"));
        let system = include_str!("../../../nix/system-updates.nix");
        let tools = include_str!("../../../nix/tool-updates.nix");
        for (_, unit) in UNITS {
            let name = unit.strip_suffix(".service").unwrap();
            assert!(
                system.contains(&format!("{name} =")) || tools.contains(&format!("{name} =")),
                "{unit}"
            );
        }
        assert!(system.contains(&format!("\"{UPDATE_TEMPLATE}\" =")));
        assert!(system.contains("update-worker update %i"));
        assert!(system.contains("update-worker recover\""));
        // The switch must never stop or restart the unit performing it.
        assert!(system.contains("restartIfChanged = false"));
    }

    /// An end without a failure stays an end. After one with a failure the unit never gives up,
    /// and waits longer each time.
    #[test]
    fn the_session_daemon_is_started_again_for_as_long_as_it_takes() {
        let module = include_str!("../../../nix/session-module.nix");
        let (_, daemon) = module
            .split_once("systemd.user.services.update-daemon = {")
            .unwrap();
        let says = |name| -> Vec<_> {
            let lines = daemon.lines().map(str::trim);
            lines.filter(|line| line.starts_with(name)).collect()
        };
        assert_eq!(
            says("unitConfig.StartLimit"),
            ["unitConfig.StartLimitIntervalSec = 0;"]
        );
        assert_eq!(
            says("Restart"),
            [
                "Restart = \"on-failure\";",
                "RestartSec = 2;",
                "RestartSteps = 4;",
                "RestartMaxDelaySec = 30;"
            ]
        );
        // Without it systemd does not hear of a healthy minute.
        assert_eq!(says("NotifyAccess"), ["NotifyAccess = \"main\";"]);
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
            "apply-delayed",
            "OnUnitActiveSec",
        ] {
            assert!(!system.contains(removed), "{removed}");
        }
        // The timer's unit checks first, then only observes.
        assert!(system.contains("update-worker check-all"));
        assert!(
            system.contains("nixos-update-check = checkService") && system.contains("\" daily\"")
        );
        assert!(!system.contains("bin/ai-tools update"));
    }
}

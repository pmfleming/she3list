//! Explicit retained-system rollback. A journal preserves both runtime and boot targets.
use crate::{config::Config, fs, process::Runner};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Transition {
    operation: String,
    started_at: u64,
    system_before: PathBuf,
    profile_before: PathBuf,
    system_after: PathBuf,
    status: String,
    deployed: bool,
}
fn journal(config: &Config) -> PathBuf {
    config.state_directory.join("rollback.json")
}

pub async fn retain_previous(config: &Config, runner: &Runner, system: &Path) -> Result<()> {
    let system = std::fs::canonicalize(system)?;
    ensure!(
        crate::transaction::is_switchable(&system),
        "previous system is not switchable"
    );
    fs::private_directory(&config.state_directory)?;
    runner
        .run(
            "nix-store",
            &[
                "--add-root".as_ref(),
                config.state_directory.join("previous-system").as_os_str(),
                "--indirect".as_ref(),
                "--realise".as_ref(),
                system.as_os_str(),
            ],
        )
        .await?;
    Ok(())
}
async fn set_profile(config: &Config, runner: &Runner, system: &Path) -> Result<()> {
    runner
        .run(
            "nix-env",
            &[
                "--profile".as_ref(),
                config.system_profile.as_os_str(),
                "--set".as_ref(),
                system.as_os_str(),
            ],
        )
        .await?;
    Ok(())
}
fn record(config: &Config, transition: &Transition) -> Result<()> {
    let dir = config.state_directory.join("generations");
    fs::private_directory(&dir)?;
    let path = dir.join("transitions.json");
    let mut history: Vec<Transition> = fs::read_json(&path)?.unwrap_or_default();
    if !history.contains(transition) {
        history.push(transition.clone());
    }
    if history.len() > 1000 {
        history.drain(..history.len() - 1000);
    }
    fs::write_json(&path, &history, 0o644)
}
/// Caller holds the deployment lock. Failure retains the journal for a retry.
pub async fn recover(config: &Config, runner: &Runner) -> Result<()> {
    let Some(mut transition) = fs::read_json::<Transition>(&journal(config))? else {
        return Ok(());
    };
    if transition.deployed {
        record(config, &transition)?;
    } else {
        let runner = runner.cleanup();
        ensure!(
            crate::transaction::is_switchable(&transition.system_before)
                && crate::transaction::is_switchable(&transition.profile_before),
            "rollback recovery systems unavailable"
        );
        set_profile(config, &runner, &transition.profile_before).await?;
        runner
            .run(
                transition.system_before.join("bin/switch-to-configuration"),
                &["switch"],
            )
            .await?;
        if transition.profile_before != transition.system_before {
            runner
                .run(
                    transition
                        .profile_before
                        .join("bin/switch-to-configuration"),
                    &["boot"],
                )
                .await?;
        }
        transition.status = "failed; original system restored".into();
        record(config, &transition)?;
    }
    fs::remove(&journal(config))?;
    for name in ["rollback-active", "rollback-profile"] {
        fs::remove(&config.state_directory.join(name))?;
    }
    Ok(())
}
pub async fn activate(config: &Config, runner: &Runner, selected: &Path) -> Result<()> {
    let _lock =
        fs::lock(&config.deployment_lock, false)?.context("another deployment is in progress")?;
    fs::private_directory(&config.state_directory)?;
    ensure!(
        !crate::transaction::Transaction::path(config).exists(),
        "recover the pending update transaction before rollback"
    );
    recover(config, runner).await?;
    let target = std::fs::canonicalize(selected)?;
    let retained = crate::generations::enumerate(
        &config.system_profile,
        &config.active_system,
        &config.active_system,
    )?;
    ensure!(
        selected.is_absolute()
            && retained.iter().any(|g| Path::new(&g.system) == target)
            && crate::transaction::is_switchable(&target),
        "rollback requires an explicitly selected retained system path"
    );
    let active = std::fs::canonicalize(&config.active_system)?;
    let profile = std::fs::canonicalize(&config.system_profile)?;
    ensure!(
        target != active || target != profile,
        "selected system is already active and selected for boot"
    );
    retain_previous(config, runner, &active).await?;
    // Root both recovery targets until the journal has been removed.
    for (name, path) in [("rollback-active", &active), ("rollback-profile", &profile)] {
        runner
            .run(
                "nix-store",
                &[
                    "--add-root".as_ref(),
                    config.state_directory.join(name).as_os_str(),
                    "--indirect".as_ref(),
                    "--realise".as_ref(),
                    path.as_os_str(),
                ],
            )
            .await?;
    }
    let mut transition = Transition {
        operation: "rollback".into(),
        started_at: crate::job::now(),
        system_before: active,
        profile_before: profile,
        system_after: target.clone(),
        status: "prepared".into(),
        deployed: false,
    };
    fs::write_json(&journal(config), &transition, 0o600)?;
    let result = async {
        set_profile(config, runner, &target).await?;
        runner
            .run(target.join("bin/switch-to-configuration"), &["switch"])
            .await?;
        ensure!(
            std::fs::canonicalize(&config.active_system)? == target,
            "rollback activation did not select the requested system"
        );
        Ok::<_, anyhow::Error>(())
    }
    .await;
    if let Err(error) = result {
        recover(config, runner)
            .await
            .context("rollback failed and recovery remains pending")?;
        return Err(error);
    }
    transition.status = "succeeded".into();
    transition.deployed = true;
    fs::write_json(&journal(config), &transition, 0o600)?;
    recover(config, runner).await?;
    for name in ["rollback-active", "rollback-profile"] {
        fs::remove(&config.state_directory.join(name))?;
    }
    Ok(())
}

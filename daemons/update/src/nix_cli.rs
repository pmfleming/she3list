//! Fixed Nix command shapes shared by deployment, rollback and package discovery.
use crate::process::Runner;
use anyhow::Result;
use std::path::Path;

/// Keep `path` alive through an indirect GC root at `root`.
pub async fn add_root(runner: &Runner, root: &Path, path: &Path) -> Result<()> {
    runner
        .run(
            "nix-store",
            &[
                "--add-root".as_ref(),
                root.as_os_str(),
                "--indirect".as_ref(),
                "--realise".as_ref(),
                path.as_os_str(),
            ],
        )
        .await?;
    Ok(())
}

/// Select `system` in `profile` without activating it.
pub async fn set_profile(runner: &Runner, profile: &Path, system: &Path) -> Result<()> {
    runner
        .run(
            "nix-env",
            &[
                "--profile".as_ref(),
                profile.as_os_str(),
                "--set".as_ref(),
                system.as_os_str(),
            ],
        )
        .await?;
    Ok(())
}

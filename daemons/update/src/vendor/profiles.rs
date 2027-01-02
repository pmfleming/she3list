//! Per-tool state; mutation requires the tool lock. Out-links never move.
use super::model::{Comparison, Hold, Release, Tool, ToolPhase, ToolState, Version, command};
use crate::{
    config::Config,
    fs::{atomic_link, private_directory, read_json, remove, sync_dir, write_json},
    job::{now, recent},
    process::Runner,
};
use anyhow::{Context, Result, ensure};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

pub struct Profiles<'a> {
    pub config: &'a Config,
    pub runner: &'a Runner,
}
impl Profiles<'_> {
    pub fn root(&self) -> PathBuf {
        self.config.ai_state_directory.join("vendor")
    }
    pub fn directory(&self, tool: Tool) -> PathBuf {
        self.root().join(tool.name())
    }
    pub fn initialize(&self, tool: Tool) -> Result<()> {
        for path in [
            &self.config.ai_state_directory,
            &self.root(),
            &self.directory(tool),
            &self.directory(tool).join("generations"),
        ] {
            private_directory(path)?;
        }
        Ok(())
    }
    fn generation(&self, tool: Tool, profile: &Path) -> Result<PathBuf> {
        let generation = profile.parent().context("profile has no generation")?;
        ensure!(
            profile.file_name().is_some_and(|name| name == "profile")
                && generation.file_name().is_some()
                && generation.parent() == Some(self.directory(tool).join("generations").as_path()),
            "profile is outside tool generations"
        );
        ensure!(
            fs::symlink_metadata(generation)?.is_dir(),
            "generation is not a regular directory"
        );
        Ok(generation.to_owned())
    }
    pub fn link(&self, tool: Tool, name: &str) -> Result<Option<PathBuf>> {
        let path = self.directory(tool).join(name);
        let Some(meta) = crate::fs::optional_metadata(&path)? else {
            return Ok(None);
        };
        ensure!(meta.is_symlink(), "profile pointer is not a symlink");
        let target = fs::read_link(path)?;
        self.generation(tool, &target)?;
        Ok(Some(target))
    }
    pub fn installed(&self, tool: Tool) -> Result<Option<Release>> {
        let release: Option<Release> = self
            .link(tool, "current")?
            .map(|profile| read_json(&profile.join("share/vendor-ai/release.json")))
            .transpose()?
            .flatten();
        if let Some(release) = &release {
            ensure!(
                release.tool == tool,
                "installed receipt selects a different tool"
            );
        }
        Ok(release)
    }
    pub fn bootstrap(&self, tool: Tool) -> Option<PathBuf> {
        let legacy = self
            .config
            .ai_state_directory
            .join("current/bin")
            .join(command(tool));
        std::iter::once(&legacy)
            .chain(self.config.vendor.bootstrap.get(&tool))
            .find(|path| path.is_file())
            .cloned()
    }
    pub fn status(&self, tool: Tool) -> Result<ToolState> {
        let directory = self.directory(tool);
        let mut state = read_json::<ToolState>(&directory.join("status.json"))?
            .unwrap_or_else(|| ToolState::empty(tool));
        ensure!(state.tool == tool, "tool status identity mismatch");
        let installed = self.installed(tool)?;
        if let Some(release) = &installed {
            state.installed_version = Some(release.version.clone());
            state.origin = "vendor".into();
            state.profile = Some(fs::canonicalize(directory.join("current"))?);
            state.last_activation = Some(
                fs::symlink_metadata(directory.join("current"))?
                    .modified()?
                    .duration_since(UNIX_EPOCH)?
                    .as_secs(),
            );
        } else {
            state.profile = self.bootstrap(tool).map(fs::canonicalize).transpose()?;
            state.installed_version = state.profile.as_deref().and_then(store_version);
            state.origin = "bootstrap".into();
        }
        state.hold = read_json(&directory.join("hold.json"))?;
        state.stale = !recent(
            state.last_successful_check.unwrap_or(0),
            now(),
            self.config.stale_seconds,
        );
        state.comparison = self.comparison(&state, installed.as_ref());
        Ok(state)
    }
    /// How the installed tool relates to the observed latest release.
    fn comparison(&self, state: &ToolState, installed: Option<&Release>) -> Option<Comparison> {
        let target = state.latest_release.as_ref()?;
        if target.tool != state.tool || state.latest_version.as_ref() != Some(&target.version) {
            return None;
        }
        let target_version = target.version.parse::<Version>().ok()?;
        let Some(version) = state.installed_version.as_ref() else {
            return Some(Comparison::Available);
        };
        Some(
            match version.parse::<Version>().ok()?.cmp(&target_version) {
                std::cmp::Ordering::Less => Comparison::Newer,
                std::cmp::Ordering::Greater => Comparison::Ahead,
                std::cmp::Ordering::Equal => {
                    // Bootstrap versions alone cannot prove an artifact is current.
                    let receipt = installed?;
                    let fingerprint = self.current_fingerprint(state.tool).ok()??;
                    if receipt == target
                        && fingerprint == target.fingerprint(&self.config.vendor).ok()?
                    {
                        Comparison::Current
                    } else {
                        Comparison::Rebuild
                    }
                }
            },
        )
    }

    pub fn report(&self, tool: Tool) -> ToolState {
        self.status(tool).unwrap_or_else(|error| {
            let mut state = ToolState::empty(tool);
            state.fail(format!("Cannot read {tool} state: {error:#}"));
            state
        })
    }
    pub fn save(&self, state: &ToolState) -> Result<()> {
        write_json(
            &self.directory(state.tool).join("status.json"),
            state,
            0o644,
        )
    }
    pub fn current_fingerprint(&self, tool: Tool) -> Result<Option<String>> {
        let value: Option<serde_json::Value> = self
            .link(tool, "current")?
            .map(|profile| read_json(&profile.with_file_name("build.json")))
            .transpose()?
            .flatten();
        Ok(value.and_then(|v| v["fingerprint"].as_str().map(str::to_owned)))
    }
    pub async fn build(&self, release: &Release, fingerprint: &str) -> Result<PathBuf> {
        let generation = tempfile::Builder::new()
            .prefix(&format!("{}-", now()))
            .tempdir_in(self.directory(release.tool).join("generations"))?;
        // Public read-only status/launchers must be able to traverse generations.
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(generation.path(), fs::Permissions::from_mode(0o755))?;
        let manifest = generation.path().join("release.json");
        let profile = generation.path().join("profile");
        write_json(&manifest, release, 0o644)?;
        write_json(
            &generation.path().join("build.json"),
            &json!({"fingerprint":fingerprint}),
            0o644,
        )?;
        self.runner
            .run(
                "nix-build",
                &[
                    self.config.vendor.recipe.as_os_str(),
                    "--argstr".as_ref(),
                    "nixpkgs".as_ref(),
                    self.config.vendor.nixpkgs.as_os_str(),
                    "--argstr".as_ref(),
                    "manifestFile".as_ref(),
                    manifest.as_os_str(),
                    "--argstr".as_ref(),
                    "piExtensions".as_ref(),
                    self.config.vendor.extensions.as_os_str(),
                    "--out-link".as_ref(),
                    profile.as_os_str(),
                    "--option".as_ref(),
                    "allow-import-from-derivation".as_ref(),
                    "true".as_ref(),
                ],
            )
            .await?;
        let built: Option<serde_json::Value> =
            read_json(&profile.join("share/vendor-ai/release.json"))?;
        ensure!(
            built == Some(serde_json::to_value(release)?),
            "built profile does not match the requested release"
        );
        self.runner.check_cancelled()?;
        let _ = generation.keep();
        Ok(profile)
    }
    pub fn activate(&self, tool: Tool, profile: &Path) -> Result<()> {
        self.generation(tool, profile)?;
        let directory = self.directory(tool);
        if let Some(old) = self.link(tool, "current")? {
            atomic_link(&directory.join("previous"), &old)?;
        }
        atomic_link(&directory.join("current"), profile)?;
        self.prune(tool)
    }
    pub fn prune(&self, tool: Tool) -> Result<()> {
        let protected = [self.link(tool, "current")?, self.link(tool, "previous")?];
        let directory = self.directory(tool).join("generations");
        for entry in fs::read_dir(&directory)? {
            let entry = entry?;
            ensure!(entry.file_type()?.is_dir(), "unexpected generation entry");
            if !protected
                .iter()
                .flatten()
                .any(|profile| *profile == entry.path().join("profile"))
            {
                private_directory(&entry.path())?;
                fs::remove_dir_all(entry.path())?;
            }
        }
        sync_dir(&directory)
    }
    pub fn rollback(&self, tool: Tool) -> Result<()> {
        let directory = self.directory(tool);
        let target = self.link(tool, "previous")?.filter(|path| path.exists());
        let current = self.link(tool, "current")?;
        ensure!(
            target.is_some() || (current.is_some() && self.bootstrap(tool).is_some()),
            "no previous {tool} profile or bootstrap fallback"
        );
        write_json(
            &directory.join("hold.json"),
            &Hold {
                since: now(),
                reason: "manual rollback".into(),
            },
            0o644,
        )?;
        if let Some(target) = target {
            self.activate(tool, &target)?;
        } else {
            atomic_link(
                &directory.join("previous"),
                current.as_deref().context("missing current profile")?,
            )?;
            remove(&directory.join("current"))?;
        }
        let mut state = self.status(tool)?;
        state.phase = ToolPhase::Held;
        state.error = Some("Rolled back; automatic updates paused until resume".into());
        state.last_activation = Some(now());
        self.save(&state)
    }
}
/// The parseable version in a bootstrap tool's store path, such as `name-1.2.3`.
fn store_version(path: &std::path::Path) -> Option<String> {
    path.to_str()?
        .split('/')
        .filter_map(|part| part.rsplit_once('-').map(|(_, v)| v))
        .find(|v| v.parse::<Version>().is_ok())
        .map(str::to_owned)
}

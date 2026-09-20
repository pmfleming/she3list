//! Host integration: shared snapshot/pruning helpers execute as the source user.
//! Their resulting root is re-copied into private storage and checked against the
//! committed root before privileged Nix evaluation. Local project code remains a
//! trusted deployment input, just as it is for an interactive rebuild.
use crate::{
    config::Config,
    process::Runner,
    source::{Stage, args, as_user, hash, user_workspace, validate_tree},
};
use anyhow::{Context, Result, ensure};
use serde_json::Value;
use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt, path::Path};

pub fn tree_identity(root: &Path) -> Result<String> {
    fn walk(root: &Path, dir: &Path, entries: &mut BTreeMap<String, Value>) -> Result<()> {
        for entry in fs::read_dir(dir)? {
            let entry = entry?;
            let path = entry.path();
            let name = path
                .strip_prefix(root)?
                .to_str()
                .context("non-UTF8 source name")?
                .to_owned();
            if name == "flake.lock" {
                continue;
            }
            let kind = entry.file_type()?;
            if kind.is_dir() {
                walk(root, &path, entries)?;
            } else if kind.is_symlink() {
                entries.insert(name, serde_json::json!(["symlink", fs::read_link(path)?]));
            } else {
                ensure!(kind.is_file(), "unsupported source type");
                entries.insert(
                    name,
                    serde_json::json!([
                        "file",
                        fs::metadata(&path)?.permissions().mode() & 0o111 != 0,
                        hash(&fs::read(path)?)
                    ]),
                );
            }
        }
        Ok(())
    }
    let mut entries = BTreeMap::new();
    walk(root, root, &mut entries)?;
    Ok(hash(&serde_json::to_vec(&entries)?))
}

pub fn copy_tree(root: &Path, destination: &Path) -> Result<()> {
    validate_tree(root, root)?;
    fn copy(from: &Path, to: &Path) -> Result<()> {
        fs::create_dir(to)?;
        for entry in fs::read_dir(from)? {
            let entry = entry?;
            let target = to.join(entry.file_name());
            let kind = entry.file_type()?;
            if kind.is_dir() {
                copy(&entry.path(), &target)?;
            } else if kind.is_symlink() {
                std::os::unix::fs::symlink(fs::read_link(entry.path())?, target)?;
            } else {
                ensure!(kind.is_file(), "unsupported source type");
                let mut options = fs::OpenOptions::new();
                use std::os::unix::fs::OpenOptionsExt;
                let mut input = options
                    .read(true)
                    .custom_flags(nix::libc::O_NOFOLLOW | nix::libc::O_NONBLOCK)
                    .open(entry.path())?;
                ensure!(
                    input.metadata()?.is_file(),
                    "source changed to a special file"
                );
                let mut output = fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(&target)?;
                std::io::copy(&mut input, &mut output)?;
                output.set_permissions(fs::Permissions::from_mode(
                    if input.metadata()?.permissions().mode() & 0o111 != 0 {
                        0o755
                    } else {
                        0o644
                    },
                ))?;
            }
        }
        Ok(())
    }
    copy(root, destination)?;
    validate_tree(destination, destination)
}

pub async fn prepare(config: &Config, runner: &Runner, stage: &mut Stage) -> Result<()> {
    let expected = tree_identity(&stage.path)?;
    let workspace = user_workspace(config)?;
    let input = workspace.path().join("input");
    copy_tree(&stage.path, &input)?;
    let destination = workspace.path().join("sources");
    let result: Value = serde_json::from_slice(
        &as_user(
            runner,
            config,
            "python3",
            &args(&[
                "-I".as_ref(),
                config.local_build_helper.as_os_str(),
                "prepare".as_ref(),
                input.as_os_str(),
                destination.as_os_str(),
                "--root-is-snapshot".as_ref(),
            ]),
        )
        .await?,
    )?;
    let root = destination.join("root");
    ensure!(
        result["flake"].as_str() == Some(&format!("path:{}", root.display())),
        "unexpected helper output root"
    );
    let prepared = stage.temporary.path().join(format!(
        "prepared-{}",
        stage
            .path
            .file_name()
            .context("no stage name")?
            .to_string_lossy()
    ));
    copy_tree(&root, &prepared)?;
    ensure!(
        tree_identity(&prepared)? == expected,
        "source helper changed committed configuration"
    );
    stage.path = prepared;
    stage.workspaces.push(workspace);
    Ok(())
}

pub async fn prune(
    config: &Config,
    runner: &Runner,
    stage: &Stage,
    bytes: &[u8],
) -> Result<Vec<u8>> {
    let workspace = user_workspace(config)?;
    let input = workspace.path().join("input");
    copy_tree(&stage.path, &input)?;
    let lock = workspace.path().join("candidate.lock");
    fs::write(&lock, bytes)?;
    if nix::unistd::geteuid().is_root() {
        let user =
            nix::unistd::User::from_name(&config.username)?.context("source user missing")?;
        nix::unistd::chown(&lock, Some(user.uid), Some(user.gid))?;
    }
    as_user(
        runner,
        config,
        "python3",
        &args(&[
            "-I".as_ref(),
            config.local_build_helper.as_os_str(),
            "prune-lock".as_ref(),
            input.as_os_str(),
            lock.as_os_str(),
        ]),
    )
    .await?;
    let bytes = fs::read(lock)?;
    let _: Value = serde_json::from_slice(&bytes)?;
    Ok(bytes)
}

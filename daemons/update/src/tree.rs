//! Snapshot traversal never follows directory symlinks. Hash encoding is part of
//! the durable approval contract; keep the original sorted JSON representation.
use crate::fs::{file_hash, hash, open_regular, optional_metadata, read_regular};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt, path::Path};

// The entry wire format is shared, but manifest and approval hash encodings are not.
#[derive(Debug, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum FileIdentity {
    File(FileTag, bool, String),
    Link(LinkTag, String),
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum FileTag {
    #[serde(rename = "file")]
    File,
}
#[derive(Debug, PartialEq, Serialize, Deserialize)]
pub enum LinkTag {
    #[serde(rename = "symlink")]
    Link,
}
pub fn file_identity(path: &Path) -> Result<Option<FileIdentity>> {
    let Some(metadata) = optional_metadata(path)? else {
        return Ok(None);
    };
    Ok(Some(if metadata.is_symlink() {
        FileIdentity::Link(
            LinkTag::Link,
            fs::read_link(path)?
                .to_str()
                .context("non-UTF8 link")?
                .into(),
        )
    } else {
        ensure!(
            metadata.is_file(),
            "unsupported configuration file: {}",
            path.display()
        );
        FileIdentity::File(FileTag::File, executable(&metadata), file_hash(path)?)
    }))
}

pub(crate) fn walk(
    root: &Path,
    relative: &Path,
    visit: &mut impl FnMut(&Path, fs::FileType) -> Result<bool>,
) -> Result<bool> {
    for entry in fs::read_dir(root.join(relative))? {
        let entry = entry?;
        let path = relative.join(entry.file_name());
        let kind = entry.file_type()?;
        if !visit(&path, kind)? {
            return Ok(false);
        }
        if kind.is_dir() && !walk(root, &path, visit)? {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn validate(root: &Path) -> Result<()> {
    walk(root, Path::new(""), &mut |relative, kind| {
        if kind.is_symlink() {
            let target = fs::canonicalize(root.join(relative))
                .context("dangling or cyclic snapshot link")?;
            ensure!(
                target.starts_with(root),
                "resolved snapshot link escapes its root"
            );
        } else {
            ensure!(
                kind.is_dir() || kind.is_file(),
                "unsupported snapshot file type"
            );
        }
        Ok(true)
    })?;
    Ok(())
}

pub(crate) fn entries(root: &Path) -> Result<BTreeMap<String, FileIdentity>> {
    let mut entries = BTreeMap::new();
    walk(root, Path::new(""), &mut |relative, kind| {
        if kind.is_dir() || relative == Path::new("flake.lock") {
            return Ok(true);
        }
        let name = relative
            .to_str()
            .context("non-UTF8 source name")?
            .to_owned();
        let path = root.join(relative);
        let value = file_identity(&path)?.context("source entry disappeared")?;
        entries.insert(name, value);
        Ok(true)
    })?;
    Ok(entries)
}

pub fn identity(root: &Path) -> Result<String> {
    Ok(hash(&serde_json::to_vec(&entries(root)?)?))
}

pub fn copy(root: &Path, destination: &Path) -> Result<()> {
    validate(root)?;
    fs::create_dir(destination)?;
    walk(root, Path::new(""), &mut |relative, kind| {
        let from = root.join(relative);
        let to = destination.join(relative);
        if kind.is_dir() {
            fs::create_dir(to)?;
        } else if kind.is_symlink() {
            std::os::unix::fs::symlink(fs::read_link(from)?, to)?;
        } else {
            ensure!(kind.is_file(), "unsupported source type");
            let mut input = open_regular(&from)?;
            let mut output = fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(to)?;
            std::io::copy(&mut input, &mut output)?;
            output.set_permissions(fs::Permissions::from_mode(
                if executable(&input.metadata()?) {
                    0o755
                } else {
                    0o644
                },
            ))?;
        }
        Ok(true)
    })?;
    validate(destination)
}

/// Compare tracked entries, including directories: a live parent symlink must
/// not hide edits even if Git's assume-unchanged/skip-worktree flags are set.
pub fn matches(live: &Path, frozen: &Path) -> Result<bool> {
    walk(frozen, Path::new(""), &mut |relative, kind| {
        if relative == Path::new("flake.lock") {
            return Ok(true);
        }
        let a = live.join(relative);
        let b = frozen.join(relative);
        let Some(meta) = crate::fs::optional_metadata(&a)? else {
            return Ok(false);
        };
        if kind.is_dir() {
            return Ok(meta.is_dir());
        }
        if kind.is_symlink() {
            return Ok(meta.is_symlink() && fs::read_link(a)? == fs::read_link(b)?);
        }
        Ok(meta.is_file()
            && executable(&meta) == executable(&fs::metadata(&b)?)
            && read_regular(&a)? == read_regular(&b)?)
    })
}

fn executable(metadata: &fs::Metadata) -> bool {
    metadata.permissions().mode() & 0o111 != 0
}

//! SQL ownership records, not clipboard URIs, authorize generated-file deletion.
use super::content::image_identity;
use crate::{
    backend::{BackendResult, operation_error},
    history_store::{ArtifactRecord, HistoryStore, current_uid},
};
use std::{
    fs,
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

pub(super) const GRACE: Duration = Duration::from_secs(60);

pub(super) struct ArtifactRegistry {
    store: HistoryStore,
    root: Option<PathBuf>,
    active: Arc<Mutex<Option<PathBuf>>>,
}
impl ArtifactRegistry {
    pub fn new(
        store: HistoryStore,
        root: Option<PathBuf>,
        active: Arc<Mutex<Option<PathBuf>>>,
    ) -> Self {
        Self {
            store,
            root,
            active,
        }
    }
    pub fn register(
        &self,
        path: &Path,
        source_entry_id: &str,
        mime: &str,
        bytes: &[u8],
    ) -> BackendResult<()> {
        if !owned_path(self.root.as_deref(), path) {
            return Err(operation_error(
                "Generated file is outside daemon ownership",
            ));
        }
        let metadata = fs::symlink_metadata(path).map_err(operation_error)?;
        if !metadata.is_file() || metadata.uid() != current_uid() || metadata.nlink() != 1 {
            return Err(operation_error("Generated file ownership is invalid"));
        }
        self.store.register_artifact(ArtifactRecord {
            path: path.to_owned(),
            source_entry_id: source_entry_id.to_owned(),
            image_identity: image_identity(mime, bytes),
            created_at: unix_time(),
            device: metadata.dev(),
            inode: metadata.ino(),
            owner: metadata.uid(),
        })?;
        // Activation happens only after successful publication; failed attempts
        // must not stop protecting the clipboard's previous generated URI.
        Ok(())
    }
    pub fn activate_if_generated(&self, path: &Path) -> BackendResult<()> {
        let generated = match path.to_str() {
            Some(path) => self.store.artifact_get(path)?.is_some(),
            // The names that are generated are texts, so this one is the person's.
            None => false,
        };
        *self.active.lock().map_err(|_| super::lock_error())? = generated.then(|| path.to_owned());
        Ok(())
    }
    pub fn observe_selection(&self, bytes: &[u8]) -> BackendResult<()> {
        let mut active = self.active.lock().map_err(|_| super::lock_error())?;
        let Some(path) = active.as_ref() else {
            return Ok(());
        };
        let still_referenced = std::str::from_utf8(bytes).ok().is_some_and(|text| {
            text.lines().any(|line| {
                url::Url::parse(line.trim())
                    .ok()
                    .and_then(|uri| uri.to_file_path().ok())
                    .as_ref()
                    == Some(path)
            })
        });
        if !still_referenced {
            *active = None;
        }
        Ok(())
    }

    pub fn clear_active_selection(&self) -> BackendResult<()> {
        *self.active.lock().map_err(|_| super::lock_error())? = None;
        Ok(())
    }
    pub fn remove_registered(&self, path: &Path) -> BackendResult<()> {
        if let Some(record) = self.store.artifact_get(
            path.to_str()
                .ok_or_else(|| operation_error("Generated path is not UTF-8"))?,
        )? {
            self.remove(&record)?;
        }
        let mut active = self.active.lock().map_err(|_| super::lock_error())?;
        if active.as_deref() == Some(path) {
            *active = None;
        }
        Ok(())
    }
    /// Each pass is bounded; SQL excludes ALL live references, independent of UI paging.
    /// Files younger than `grace` are kept, so a just-generated file can be published.
    pub fn reconcile(&self, grace: Duration) -> BackendResult<usize> {
        self.prune(unix_time().saturating_sub(grace.as_secs()))
    }
    /// Remove all generated files, and name those that are left and why.
    pub fn clear_all(&self) -> BackendResult<Vec<String>> {
        self.clear_active_selection()?;
        let mut left = Vec::new();
        for record in self.store.artifact_candidates(u64::MAX, usize::MAX)? {
            let path = record.path.display();
            match self.remove(&record) {
                Ok(Outcome::Removed | Outcome::Gone) => {}
                Ok(Outcome::Left(why)) => left.push(format!("{path} ({why})")),
                Ok(Outcome::Replaced) => {
                    left.push(format!("{path} (it is not the file that was made there)"));
                    // Not the daemon's, and it never will be.
                    self.store.forget_artifact(&record.path)?;
                }
                Err(error) => left.push(format!("{path} ({error})")),
            }
        }
        Ok(left)
    }
    /// Remove all that no entry refers to. The registry is bounded, so one pass has them all.
    /// A failure is reported, but keeps none of the others from being removed.
    fn prune(&self, before: u64) -> BackendResult<usize> {
        let active = self.active.lock().map_err(|_| super::lock_error())?.clone();
        let (mut removed, mut result) = (0, Ok(()));
        for record in self.store.artifact_candidates(before, usize::MAX)? {
            if active.as_deref() == Some(Path::new(&record.path)) {
                continue;
            }
            match self.remove(&record) {
                Ok(outcome) => removed += usize::from(matches!(outcome, Outcome::Removed)),
                Err(error) => result = result.and(Err(error)),
            }
        }
        result.map(|()| removed)
    }
    /// Unlink a still-owned file and forget its record. The record of a file that stays is
    /// kept, so that it can be removed later and a wipe can name it.
    fn remove(&self, record: &ArtifactRecord) -> BackendResult<Outcome> {
        let outcome = self.unlink_owned(record)?;
        if matches!(outcome, Outcome::Removed | Outcome::Gone) {
            self.store.forget_artifact(&record.path)?;
        }
        Ok(outcome)
    }
    fn unlink_owned(&self, record: &ArtifactRecord) -> BackendResult<Outcome> {
        let metadata = match fs::symlink_metadata(&record.path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(Outcome::Gone),
            Err(error) => return Err(operation_error(error)),
        };
        if !owned_path(self.root.as_deref(), &record.path) {
            return Ok(Outcome::Left(
                "others can write to its folder, or it is not the folder for generated pictures",
            ));
        }
        // Replaced files, symlinks, directories and hard links are never unlinked.
        if !record.describes(&metadata) || record.owner != current_uid() {
            return Ok(Outcome::Replaced);
        }
        if metadata.nlink() != 1 {
            return Ok(Outcome::Left("it has a second name in another place"));
        }
        fs::remove_file(&record.path).map_err(operation_error)?;
        Ok(Outcome::Removed)
    }
}
enum Outcome {
    Removed,
    /// There was no file any more.
    Gone,
    /// There is another file in its place, which is not the daemon's.
    Replaced,
    /// It cannot be proved that removing it is safe, for this reason.
    Left(&'static str),
}
fn owned_path(root: Option<&Path>, path: &Path) -> bool {
    let Some(root) = root else { return false };
    if path.parent() != Some(root) {
        return false;
    }
    // Reject a symlinked ownership root or ancestors; never traverse into arbitrary directories.
    if fs::canonicalize(root).ok().as_deref() != Some(root) {
        return false;
    }
    let Ok(metadata) = fs::symlink_metadata(root) else {
        return false;
    };
    if !metadata.is_dir() || metadata.uid() != current_uid() || metadata.mode() & 0o022 != 0 {
        return false;
    }
    let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
        return false;
    };
    let Some((id, extension)) = name
        .strip_prefix("clipboard-")
        .and_then(|name| name.rsplit_once('.'))
    else {
        return false;
    };
    Uuid::parse_str(id).is_ok()
        && matches!(
            extension,
            "png" | "jpg" | "webp" | "gif" | "bmp" | "tiff" | "svg"
        )
}
fn unix_time() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn registry() -> (tempfile::TempDir, PathBuf, ArtifactRegistry) {
        let directory = tempfile::tempdir().unwrap();
        let store = HistoryStore::open(&directory.path().join("history.db")).unwrap();
        let root = directory.path().join("generated");
        fs::create_dir(&root).unwrap();
        let registry = ArtifactRegistry {
            store,
            root: Some(root.clone()),
            active: Arc::default(),
        };
        (directory, root, registry)
    }
    #[test]
    fn staging_does_not_replace_active_selection_until_publication() {
        let (_directory, root, registry) = registry();
        let paths: Vec<_> = (0..2)
            .map(|_| root.join(format!("clipboard-{}.png", Uuid::new_v4())))
            .collect();
        for path in &paths {
            fs::write(path, b"image").unwrap();
        }
        registry
            .register(&paths[0], "source", "image/png", b"image")
            .unwrap();
        registry.activate_if_generated(&paths[0]).unwrap();
        registry
            .register(&paths[1], "source", "image/png", b"image")
            .unwrap();
        assert_eq!(registry.active.lock().unwrap().as_ref(), Some(&paths[0]));
        let uri = url::Url::from_file_path(&paths[0]).unwrap();
        registry.observe_selection(uri.as_str().as_bytes()).unwrap();
        assert_eq!(registry.active.lock().unwrap().as_ref(), Some(&paths[0]));
        registry
            .observe_selection(b"other clipboard content")
            .unwrap();
        assert!(registry.active.lock().unwrap().is_none());
    }

    #[test]
    fn reconciliation_never_unlinks_replacements_or_arbitrary_uris() {
        let (_directory, root, registry) = registry();
        let path = root.join(format!("clipboard-{}.png", Uuid::new_v4()));
        fs::write(&path, b"image").unwrap();
        registry
            .register(&path, "source", "image/png", b"image")
            .unwrap();
        let unrelated = root.join("unrelated.png");
        fs::write(&unrelated, b"private").unwrap();
        assert!(
            registry
                .register(&unrelated, "source", "image/png", b"private")
                .is_err()
        );
        fs::rename(&path, root.join("original")).unwrap();
        std::os::unix::fs::symlink(&unrelated, &path).unwrap();
        assert_eq!(registry.clear_all().unwrap().len(), 1);
        assert!(path.symlink_metadata().unwrap().file_type().is_symlink());
        assert_eq!(fs::read(&unrelated).unwrap(), b"private");
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"replacement").unwrap();
        // Without a record nothing is known of it any more.
        assert!(registry.clear_all().unwrap().is_empty());
        assert_eq!(fs::read(&path).unwrap(), b"replacement");
        fs::remove_file(&path).unwrap();
        fs::rename(root.join("original"), &path).unwrap();
        // Replaced ownership was forgotten, never inferred from a name again.
        assert!(registry.clear_all().unwrap().is_empty());
        registry
            .register(&path, "source", "image/png", b"image")
            .unwrap();
        assert!(registry.clear_all().unwrap().is_empty());
        assert!(!path.exists());
        assert!(unrelated.exists());
    }

    #[test]
    fn a_wipe_names_the_generated_files_it_leaves_and_why() {
        use std::os::unix::fs::PermissionsExt;
        let (_directory, root, registry) = registry();
        let made = || {
            let path = root.join(format!("clipboard-{}.png", Uuid::new_v4()));
            fs::write(&path, b"image").unwrap();
            registry
                .register(&path, "source", "image/png", b"image")
                .unwrap();
            path
        };
        let (linked, replaced, plain) = (made(), made(), made());
        fs::hard_link(&linked, root.join("second")).unwrap();
        fs::rename(&replaced, root.join("moved")).unwrap();
        fs::write(&replaced, b"other").unwrap();
        // The housekeeping before the wipe forgets none of them.
        assert_eq!(registry.reconcile(Duration::ZERO).unwrap(), 1);
        assert!(!plain.exists());
        let open = |mode| fs::set_permissions(&root, fs::Permissions::from_mode(mode)).unwrap();
        open(0o770);
        let left = registry.clear_all().unwrap();
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left.iter().all(|it| it.contains("others can write")));
        open(0o700);
        let mut left = registry.clear_all().unwrap();
        left.sort_by_key(|it| it.contains("second name"));
        assert_eq!(left.len(), 2, "{left:?}");
        assert!(left[0].starts_with(replaced.to_str().unwrap()), "{left:?}");
        assert!(left[0].contains("not the file that was made"), "{left:?}");
        assert!(left[1].starts_with(linked.to_str().unwrap()), "{left:?}");
        assert!(linked.exists() && replaced.exists());
        // Removable again, so the next wipe has it.
        fs::remove_file(root.join("second")).unwrap();
        assert!(registry.clear_all().unwrap().is_empty());
        assert!(!linked.exists() && replaced.exists());
    }
}

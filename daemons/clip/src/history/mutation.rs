use super::{
    HistoryBackend,
    artifacts::{ArtifactRegistry, GRACE},
    content::{MAX_THUMBNAIL_BYTES, ResolvedContent, ResolvedImage, read_edited_image},
    operation::{
        OperationCompletion, OperationControl, private_directory, private_file, unique_path,
    },
    run_blocking,
};
use crate::{
    backend::{
        BackendError, BackendErrorKind, BackendResult, EntryTarget, invalid_data as invalid_entry,
        operation_error,
    },
    history_store::{HistoryStore, Unfinished},
    model::{EntryAction, EntryKind, OperationKind, OperationResult, OperationStatus},
    selection::{Uncleared, effective_limit, plain, read_path, secret, validate_size},
};
use clip_api::{
    LEFT_AFTER_DELETING, LEFT_AFTER_EDITING,
    params::{Content, FilePath},
};
use shelllist_daemon_core::socket::Secret;
use std::{
    borrow::Cow,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::{Arc, atomic::Ordering},
    time::Duration,
};
use url::Url;

pub(super) struct AnnotationStage {
    input: PathBuf,
    output: PathBuf,
    opaque_id: String,
    revision: u64,
    max_bytes: u64,
}
impl HistoryBackend {
    /// After an entry was edited, remove the copies of its content before. The edit is
    /// committed, so a failure is only told along with the result.
    pub(super) fn remove_former(&self) -> Option<String> {
        self.remove_copies().err().map(|error| {
            format!("A copy of the content before is left, which is tried again: {error}")
        })
    }
    /// Remove the content files and thumbnails that belong to no entry any more.
    fn remove_copies(&self) -> BackendResult<()> {
        // Each is tried, whatever becomes of the other.
        let contents = self.store().and_then(|store| store.remove_doomed());
        contents.and(self.remove_lost_thumbnails())
    }
    /// Delete entries, all or none. A failure after that says that they are deleted.
    fn delete(&self, targets: &[EntryTarget]) -> BackendResult<()> {
        self.store()?.remove_many(targets)?;
        self.remove_copies().map_err(|error| {
            BackendError::new(BackendErrorKind::CopyLeft, format!(
                "The entries are deleted, but a copy of their content is left, which is tried again: {error}"
            ))
        })
    }
    fn track_image_file(
        &self,
        path: &Path,
        created: bool,
        source_id: &str,
        mime: &str,
        bytes: &[u8],
    ) -> BackendResult<()> {
        if !created {
            return Ok(());
        }
        self.artifact_registry()?
            .register(path, source_id, mime, bytes)
            .inspect_err(|_| {
                let _ = fs::remove_file(path);
            })
    }
    fn rollback_image_file(&self, path: &Path, created: bool) -> BackendResult<()> {
        if created {
            self.artifact_registry()?.remove_registered(path)?;
        }
        Ok(())
    }
    pub(super) fn restore_entry(
        &self,
        id: &str,
        expected: Option<u64>,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        let (summary, bytes) = selected_bytes(self, id, expected, max_bytes)?;
        publish_entry(self, &summary, bytes, max_bytes)?;
        // Publication succeeded; failing to record it must not report a failed copy.
        if let Err(error) = self.store()?.promote(&summary.id) {
            tracing::warn!(%error, "Published entry could not be marked current");
        }
        self.selection_changed()?;
        Ok(crate::model::acted(
            EntryAction::Copy,
            "Entry published to the Wayland clipboard",
        ))
    }
    pub(super) fn selection_changed(&self) -> BackendResult<()> {
        *self
            .active_artifact
            .lock()
            .map_err(|_| super::lock_error())? = None;
        Ok(())
    }
    pub(super) fn save_image_file(
        &self,
        id: &str,
        expected: Option<u64>,
        max_bytes: u64,
    ) -> BackendResult<OperationResult> {
        let (summary, bytes) = selected_image(self, id, expected, max_bytes)?;
        let content = resolved_content(&summary.mime, plain(&bytes), max_bytes);
        let path = prepare_image_file(self, &content, plain(&bytes))?;
        let created = matches!(path, Cow::Owned(_));
        self.track_image_file(&path, created, &summary.id, content.mime(), plain(&bytes))?;
        if let Err(error) = publish_image_uri(self, &path, max_bytes) {
            self.rollback_image_file(&path, created)?;
            return Err(error);
        }
        // It is on the clipboard already, so this is no refusal to have copied it.
        self.artifact_registry()
            .and_then(|it| it.activate_if_generated(&path))
            .map_err(|error| error.of_kind(BackendErrorKind::OperationFailed))?;
        let mut result = crate::model::acted(
            EntryAction::ImageAsFile,
            if created {
                "Image file copied"
            } else {
                "Image file link copied"
            },
        );
        result.path = Some(FilePath::new(path));
        Ok(result)
    }
    pub(super) fn launch_annotation(
        &self,
        staged: AnnotationStage,
    ) -> BackendResult<OperationResult> {
        let backend = self.clone();
        self.operations.launch(
            OperationKind::Entry(EntryAction::Annotate),
            "Image editor started",
            vec![staged.input.clone(), staged.output.clone()],
            move |control| run_annotation(backend, staged, control),
            |_| async {},
        )
    }
    pub(super) fn stage_annotation(
        &self,
        id: &str,
        expected: Option<u64>,
        max_bytes: u64,
    ) -> BackendResult<AnnotationStage> {
        let limit = max_bytes.min(MAX_THUMBNAIL_BYTES);
        let (summary, bytes) = selected_image(self, id, expected, limit)?;
        let content = resolved_content(&summary.mime, plain(&bytes), limit);
        let (mime, image_bytes) = match content.image() {
            Some(ResolvedImage::Inline { mime, .. }) => (*mime, bytes),
            Some(ResolvedImage::LocalFile(source)) => {
                (source.mime, secret(read_path(&source.path, limit)?))
            }
            None => return Err(invalid_entry("Only image entries support this action")),
        };
        let directory = self.runtime_directory("clip-daemon/edits")?;
        let input = unique_path(&directory, image_extension(mime));
        let output = unique_path(&directory, "png");
        write_private(&input, plain(&image_bytes))?;
        Ok(AnnotationStage {
            input,
            output,
            opaque_id: id.to_owned(),
            revision: summary.revision,
            max_bytes: limit,
        })
    }
    pub(super) fn remove_entry(
        &self,
        id: &str,
        expected: Option<u64>,
    ) -> BackendResult<OperationResult> {
        let expected_revision = self.store()?.summary(id, expected)?.revision;
        self.delete(&[EntryTarget {
            opaque_id: id.to_owned(),
            expected_revision,
        }])?;
        Ok(crate::model::acted(
            EntryAction::Delete,
            &format!("Clipboard entry deleted. {LEFT_AFTER_DELETING}"),
        ))
    }
    pub(super) fn remove_entries(&self, targets: &[EntryTarget]) -> BackendResult<OperationResult> {
        // The worker validates every target and deletes in one SQL transaction.
        self.delete(targets)?;
        let count = targets.len();
        Ok(crate::model::completed(
            OperationKind::DeleteMany,
            &format!(
                "{count} clipboard {} deleted. {LEFT_AFTER_DELETING}",
                if count == 1 { "entry" } else { "entries" }
            ),
        ))
    }
    pub(super) fn move_entry(
        &self,
        id: &str,
        expected: Option<u64>,
        favorite: bool,
    ) -> BackendResult<OperationResult> {
        let store = self.store()?;
        let revision = store.summary(id, expected)?.revision;
        store.favorite(id, revision, favorite)?;
        Ok(crate::model::acted(
            if favorite {
                EntryAction::Favorite
            } else {
                EntryAction::Unfavorite
            },
            "Favorite state updated",
        ))
    }
    /// Remove the pictures that were staged for an editor or a screenshot. No operation may
    /// be running.
    fn clear_staged(&self) -> BackendResult<()> {
        let Some(root) = &self.config.runtime_dir else {
            return Ok(());
        };
        match fs::remove_dir_all(root.join("clip-daemon")) {
            Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                Err(operation_error(error))
            }
            _ => Ok(()),
        }
    }
    /// What an earlier run could not remove any more.
    pub(super) fn remove_leftovers(&self) -> BackendResult<()> {
        // Each is tried, whatever becomes of the other.
        let staged = self.clear_staged();
        staged.and(self.remove_lost_thumbnails())
    }
    pub(super) fn cleanup_artifacts(&self) -> BackendResult<OperationResult> {
        let removed = cleanup(self, |images| images.reconcile(GRACE))?;
        Ok(crate::model::acted(
            EntryAction::Cleanup,
            &format!("Clipboard caches cleared; {removed} unreferenced generated files removed"),
        ))
    }
    pub(super) fn wipe_entries(&self) -> BackendResult<OperationResult> {
        self.searches().last.clear();
        let store = self.store()?;
        let wiped = store.wipe();
        self.searches().last.clear();
        let (left, unfinished) = match wiped {
            Ok(left) => (left, None),
            Err(error) if error.is_uncertain() => (Vec::new(), Some(error)),
            // The history is as it was, so everything made from it stays too.
            Err(error) => return Err(error),
        };
        let (left, unfinished) = self.after_wipe(&store, left, unfinished);
        let left = (!left.is_empty()).then(|| left.join(". "));
        if let Some(error) = unfinished {
            return Err(BackendError::uncertain(match left {
                Some(left) => format!("{error}. {left}"),
                None => error.to_string(),
            }));
        }
        let message = match left {
            Some(_) => "The history is wiped, but not everything of it is gone",
            None => "Clipboard history and clipboard cleared",
        };
        let mut result = crate::model::completed(OperationKind::Wipe, message);
        result.warning = left;
        Ok(result)
    }
    /// At the start: what a wipe had still to do when the daemon was killed.
    pub(super) fn finish_wipe(&self) -> BackendResult<()> {
        let store = self.store()?;
        match store.unfinished() {
            Ok(None) => {}
            Ok(Some(Unfinished::Skip)) => self.uncleared.store(true, Ordering::SeqCst),
            // It is not known, so what is there is not recorded either.
            Err(error) => {
                self.uncleared.store(true, Ordering::SeqCst);
                return Err(error);
            }
            Ok(Some(Unfinished::Clear)) => {
                let (left, unfinished) = self.after_wipe(&store, Vec::new(), None);
                if let Some(error) = unfinished {
                    return Err(error);
                }
                if !left.is_empty() {
                    tracing::warn!(left = left.join(". "), "A wipe was finished at the start");
                }
            }
        }
        Ok(())
    }
    /// Something was recorded, so that is on the clipboard now, and not what was there before
    /// the wipe.
    pub(super) fn copied_since(&self) {
        if self.uncleared.swap(false, Ordering::SeqCst)
            && let Err(error) = self.store().and_then(|it| it.set_unfinished(None))
        {
            tracing::warn!(%error, "What is on the clipboard at the next start will not be recorded");
        }
    }
    /// Everything of a wipe but the history itself, which is empty now. Takes what is left of
    /// that, and returns what is left of all; the error says that nobody knows.
    fn after_wipe(
        &self,
        store: &HistoryStore,
        mut history: Vec<String>,
        mut unfinished: Option<BackendError>,
    ) -> (Vec<String>, Option<BackendError>) {
        let mut left = Vec::new();
        // What was copied last is on the clipboard too. While recording is stopped, so that
        // what somebody copies next is not taken for it. The primary selection is not touched,
        // as the daemon neither records nor sets it.
        let old = match self.selection.clear() {
            Ok(()) => None,
            Err(refilled @ Uncleared::Refilled(_)) => {
                left.push(refilled.to_string());
                None
            }
            Err(uncleared) => {
                left.push(format!("{uncleared}. The daemon does not record it again"));
                Some(Unfinished::Skip)
            }
        };
        self.uncleared.store(old.is_some(), Ordering::SeqCst);
        // These files have parts of the history too. What cannot be removed now is tried again
        // at the next start.
        let (mut pictures, mut removed) = (Vec::new(), false);
        let cleaned = cleanup(self, |images| {
            removed = !store.artifacts()?.is_empty();
            pictures = images.clear_all()?;
            Ok(0)
        });
        if let Err(error) = cleaned {
            left.push(format!("A file made from the history is left: {error}"));
        }
        if !pictures.is_empty() {
            // The answer has a bounded size.
            let more = pictures.len().saturating_sub(3);
            pictures.truncate(3);
            let more = (more > 0).then(|| format!(" and {more} more"));
            left.push(format!(
                "Pictures made from the history are left: {}{}",
                pictures.join(", "),
                more.unwrap_or_default()
            ));
        }
        // The new history had the records of the pictures, to know which ones to remove. What
        // was in them is in its file still, so that one is replaced too.
        let empty = || store.held().is_ok_and(|held| held == (0, 0));
        if removed && unfinished.is_none() && empty() {
            match store.wipe() {
                Ok(left) => history = left,
                Err(error) if error.is_uncertain() => unfinished = Some(error),
                Err(error) => left.push(format!(
                    "The history's file still names the pictures that were made from it: {error}"
                )),
            }
        }
        // Only now: whatever a kill has kept from being done, the next start does all of it.
        if unfinished.is_none()
            && let Err(error) = store.set_unfinished(old)
        {
            left.push(format!(
                "The next start clears the clipboard once more: {error}"
            ));
        }
        history.append(&mut left);
        (history, unfinished)
    }
}
/// Remove the thumbnails, the staged pictures, and with `images` the generated ones. A failure
/// is reported, but keeps none of the others from being removed.
fn cleanup(
    backend: &HistoryBackend,
    images: impl FnOnce(&ArtifactRegistry) -> BackendResult<usize>,
) -> BackendResult<usize> {
    let cache = super::content::clear_cache(&backend.config);
    let staged = backend.clear_staged();
    let images = backend.artifact_registry().and_then(|it| images(&it));
    cache.and(staged).and(images)
}
async fn run_annotation(
    backend: HistoryBackend,
    staged: AnnotationStage,
    control: Arc<OperationControl>,
) -> BackendResult<OperationCompletion> {
    let AnnotationStage {
        input,
        output,
        opaque_id,
        revision,
        max_bytes,
    } = staged;
    tokio::time::sleep(Duration::from_millis(150)).await;
    backend.operations.edit(&input, &output).await?;
    if !output.is_file() {
        return Err(operation_error("Image edit was cancelled"));
    }
    if !control.begin_commit() {
        return Err(operation_error("Image edit was cancelled before commit"));
    }
    run_blocking(move || {
        let _transaction = backend
            .transaction
            .lock()
            .map_err(|_| super::lock_error())?;
        apply_annotation(&backend, &opaque_id, revision, &output, max_bytes)
    })
    .await
}
fn apply_annotation(
    backend: &HistoryBackend,
    id: &str,
    revision: u64,
    output: &Path,
    max_bytes: u64,
) -> BackendResult<OperationCompletion> {
    let bytes = read_edited_image(output, max_bytes)
        .ok_or_else(|| operation_error("Annotation returned an invalid image"))?;
    backend
        .store()?
        .replace(id, revision, "image/png", &bytes)?;
    let left = backend.remove_former();
    let mut completion = OperationCompletion {
        status: OperationStatus::Completed,
        message: format!("Image edit completed. {LEFT_AFTER_EDITING}"),
        warning: left,
    };
    // Capture deduplicates against the committed image using SQL MIME/content identity.
    if let Err(error) = backend
        .selection
        .publish("image/png", secret(bytes), max_bytes)
        .and_then(|_| backend.selection_changed())
    {
        completion.message = format!("Image edit committed. {LEFT_AFTER_EDITING}");
        let failed = format!("Clipboard publication failed: {error}");
        completion.warning = Some(match completion.warning {
            Some(left) => format!("{failed}. {left}"),
            None => failed,
        });
    }
    Ok(completion)
}
fn selected_bytes(
    backend: &HistoryBackend,
    id: &str,
    expected: Option<u64>,
    max_bytes: u64,
) -> BackendResult<(crate::model::EntrySummary, Secret<Content>)> {
    let mut stored = backend.selected(id, expected)?;
    validate_size(stored.bytes().len() as u64, max_bytes)?;
    // Internal content resolution needs the captured MIME, not the semantic UI
    // label (a file URI can have an image/png summary but still contain a URI).
    stored.summary.mime = stored.mime;
    Ok((stored.summary, stored.bytes))
}
fn selected_image(
    backend: &HistoryBackend,
    id: &str,
    expected: Option<u64>,
    max_bytes: u64,
) -> BackendResult<(crate::model::EntrySummary, Secret<Content>)> {
    let selected = selected_bytes(backend, id, expected, max_bytes)?;
    (selected.0.kind == EntryKind::Image)
        .then_some(selected)
        .ok_or_else(|| invalid_entry("Only image entries support this action"))
}
fn resolved_content<'a>(mime: &'a str, bytes: &[u8], max_bytes: u64) -> ResolvedContent<'a> {
    ResolvedContent::resolve(mime, bytes, effective_limit(max_bytes))
}
fn publish_entry(
    backend: &HistoryBackend,
    summary: &crate::model::EntrySummary,
    bytes: Secret<Content>,
    max_bytes: u64,
) -> BackendResult<()> {
    let content = resolved_content(&summary.mime, plain(&bytes), max_bytes);
    if summary.kind == EntryKind::Image && content.kind() != EntryKind::Image {
        return Err(invalid_entry(
            "Clipboard image file is missing, unsafe, invalid, or exceeds the size limit",
        ));
    }
    match content.local_image() {
        Some(source) => backend
            .selection
            .publish_file(source.mime, &source.path, max_bytes),
        None => backend.selection.publish(content.mime(), bytes, max_bytes),
    }
}
fn prepare_image_file<'a>(
    backend: &HistoryBackend,
    content: &'a ResolvedContent<'_>,
    bytes: &[u8],
) -> BackendResult<Cow<'a, Path>> {
    match content.image() {
        Some(ResolvedImage::LocalFile(source)) => Ok(Cow::Borrowed(&source.path)),
        Some(ResolvedImage::Inline { mime, .. }) => {
            let path = unique_path(&image_directory(backend)?, image_extension(mime));
            write_private(&path, bytes)?;
            Ok(Cow::Owned(path))
        }
        None => Err(invalid_entry("Only image entries support this action")),
    }
}
fn publish_image_uri(backend: &HistoryBackend, path: &Path, max_bytes: u64) -> BackendResult<()> {
    let uri = Url::from_file_path(path)
        .map_err(|_| operation_error("Could not create image file URI"))?;
    backend
        .selection
        .publish_file_link(secret(format!("{uri}\r\n")), max_bytes)
}
fn image_directory(backend: &HistoryBackend) -> BackendResult<PathBuf> {
    let directory = backend.config.generated_images.clone();
    private_directory(directory.ok_or_else(|| operation_error("HOME is unavailable"))?)
}
fn write_private(path: &Path, bytes: &[u8]) -> BackendResult<()> {
    let mut file = private_file(path)?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(operation_error)
        .inspect_err(|_| {
            let _ = fs::remove_file(path);
        })
}
fn image_extension(mime: &str) -> &'static str {
    match mime.split(';').next().unwrap_or(mime) {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        "image/tiff" => "tiff",
        "image/svg+xml" => "svg",
        _ => "png",
    }
}
#[cfg(test)]
mod tests {
    #[test]
    fn local_image_actions_use_captured_mime_not_the_semantic_label() {
        use crate::history_store::{HistoryStore, StorePolicy};
        let directory = tempfile::tempdir().unwrap();
        let image = directory.path().join("image.png");
        image::RgbaImage::new(2, 3).save(&image).unwrap();
        let uri = format!("{}\r\n", url::Url::from_file_path(&image).unwrap());
        let store = HistoryStore::open(&directory.path().join("store/history.db")).unwrap();
        store
            .apply_policy(StorePolicy {
                admission: true,
                ..Default::default()
            })
            .unwrap();
        let entry = store.insert("text/uri-list", uri.as_bytes()).unwrap();
        assert_eq!(entry.mime, "image/png");
        let backend = super::HistoryBackend::from_store(store.clone());
        let (internal, bytes) =
            super::selected_image(&backend, &entry.id, Some(entry.revision), 1024).unwrap();
        assert_eq!(internal.mime, "text/uri-list");
        assert_eq!(super::plain(&bytes), uri.as_bytes());
        let error =
            super::selected_image(&backend, &entry.id, Some(entry.revision), 1).unwrap_err();
        assert_eq!(
            error.kind,
            crate::backend::BackendErrorKind::TooLarge { most: 1 }
        );
        let content = super::resolved_content(&internal.mime, super::plain(&bytes), 1024);
        assert_eq!(content.local_image().unwrap().path, image);
        let details =
            crate::history::content::entry_details(store.get(&entry.id, None).unwrap(), 1024);
        assert_eq!(details.image.unwrap().height, 3);
        assert_eq!(details.files.len(), 1);
        assert_eq!(details.entry.mime, "image/png");
        store.shutdown().unwrap();
    }

    #[test]
    fn files_go_to_the_configured_folders_and_nowhere_without_them() {
        use crate::{Config, history_store::StorePolicy};
        let directory = tempfile::tempdir().unwrap();
        let folder = |name| Some(directory.path().join(name));
        let config = Config {
            runtime_dir: folder("run"),
            history: folder("store/history.db"),
            cache_dir: folder("cache"),
            generated_images: folder("images"),
            ..Config::default()
        };
        let backend = super::HistoryBackend::open(&config).unwrap();
        let store = backend.store().unwrap();
        let admission = StorePolicy {
            admission: true,
            ..Default::default()
        };
        store.apply_policy(admission).unwrap();
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbaImage::new(2, 3)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        let entry = store.insert("image/png", &png).unwrap();
        let revision = Some(entry.revision);

        let thumbnail = backend.thumbnail_sync(&entry.id, revision, 64).unwrap();
        assert!(
            std::path::Path::new(thumbnail.path.reveal_secret())
                .starts_with(folder("cache").unwrap())
        );
        let edit = backend.stage_annotation(&entry.id, revision, 1024).unwrap();
        assert!(edit.input.starts_with(folder("run").unwrap()));
        assert_eq!(std::fs::read(&edit.input).unwrap(), png);
        let content = super::resolved_content("image/png", &png, 1024);
        let file = super::prepare_image_file(&backend, &content, &png).unwrap();
        assert!(file.starts_with(folder("images").unwrap()));
        backend.cleanup_artifacts().unwrap();
        assert!(!folder("cache").unwrap().exists() && !edit.input.exists());

        let nowhere = super::HistoryBackend::from_store(store.clone());
        assert!(nowhere.thumbnail_sync(&entry.id, revision, 64).is_err());
        assert!(nowhere.stage_annotation(&entry.id, revision, 1024).is_err());
        assert!(super::prepare_image_file(&nowhere, &content, &png).is_err());
        store.shutdown().unwrap();
    }

    /// Pictures made from an entry are copies of it, so they go with it.
    #[test]
    fn deleting_and_wiping_take_the_pictures_along() {
        use crate::{Config, history_store::StorePolicy};
        let directory = tempfile::tempdir().unwrap();
        let folder = |name| Some(directory.path().join(name));
        let config = Config {
            runtime_dir: folder("run"),
            history: folder("store/history.db"),
            cache_dir: folder("cache"),
            generated_images: folder("images"),
            ..Config::default()
        };
        let backend = super::HistoryBackend::open(&config).unwrap();
        let store = backend.store().unwrap();
        let admission = StorePolicy {
            admission: true,
            ..Default::default()
        };
        store.apply_policy(admission).unwrap();
        let mut entries = Vec::new();
        for width in [2, 3, 4] {
            let mut png = std::io::Cursor::new(Vec::new());
            image::RgbaImage::new(width, 3)
                .write_to(&mut png, image::ImageFormat::Png)
                .unwrap();
            let entry = store.insert("image/png", &png.into_inner()).unwrap();
            let thumbnail = backend.thumbnail_sync(&entry.id, None, 64).unwrap();
            entries.push((
                entry,
                std::path::PathBuf::from(thumbnail.path.reveal_secret()),
            ));
        }
        let there = || entries.iter().map(|it| it.1.exists()).collect::<Vec<_>>();
        let deleted = backend.remove_entry(&entries[0].0.id, None).unwrap();
        // Whoever deletes is told what that does not do.
        assert!(deleted.message.ends_with(clip_api::LEFT_AFTER_DELETING));
        assert_eq!(there(), [false, true, true]);
        let target = crate::backend::EntryTarget {
            opaque_id: entries[1].0.id.clone(),
            expected_revision: entries[1].0.revision,
        };
        backend.remove_entries(&[target]).unwrap();
        assert_eq!(there(), [false, false, true]);

        // As a crash would leave them: a staged picture, and a thumbnail without its entry.
        let id = &entries[2].0.id;
        let staged = backend.stage_annotation(id, None, 1024).unwrap();
        std::fs::write(&entries[0].1, b"left").unwrap();
        store.shutdown().unwrap();
        drop((store, backend));
        let backend = super::HistoryBackend::open(&config).unwrap();
        assert!(!staged.input.exists());
        assert_eq!(there(), [false, false, true]);

        let staged = backend.stage_annotation(id, None, 1024).unwrap();
        // A wipe that leaves something says so.
        let cache = folder("cache").unwrap();
        std::fs::rename(&cache, folder("aside").unwrap()).unwrap();
        std::fs::write(&cache, b"not a folder").unwrap();
        let error = backend.wipe_entries().unwrap().warning.unwrap();
        assert!(error.contains("made from the history is left"), "{error}");
        assert_eq!(backend.store().unwrap().artifacts().unwrap(), []);
        std::fs::remove_file(&cache).unwrap();
        std::fs::rename(folder("aside").unwrap(), &cache).unwrap();
        assert_eq!(backend.wipe_entries().unwrap().warning, None);
        assert!(!staged.input.exists() && !cache.exists());
        backend.store().unwrap().shutdown().unwrap();
    }

    fn picture(width: u32) -> Vec<u8> {
        let mut png = std::io::Cursor::new(Vec::new());
        // Noise, so that a wide one is a large content.
        let image = image::RgbaImage::from_fn(width, 90, |x, y| {
            let n = (x * 90 + y).wrapping_mul(2_654_435_761);
            image::Rgba((n ^ (n >> 13)).wrapping_mul(1_540_483_477).to_le_bytes())
        });
        image.write_to(&mut png, image::ImageFormat::Png).unwrap();
        png.into_inner()
    }
    /// All folders in `directory`, and recording.
    fn made_up(directory: &std::path::Path) -> super::HistoryBackend {
        use crate::{Config, history_store::StorePolicy};
        let folder = |name| Some(directory.join(name));
        let backend = super::HistoryBackend::open(&Config {
            runtime_dir: folder("run"),
            history: folder("store/history.db"),
            cache_dir: folder("cache"),
            generated_images: folder("images"),
            ..Config::default()
        })
        .unwrap();
        let admission = StorePolicy {
            admission: true,
            ..Default::default()
        };
        backend.store().unwrap().apply_policy(admission).unwrap();
        backend
    }
    fn files_in(folder: std::path::PathBuf) -> Vec<std::path::PathBuf> {
        let files = std::fs::read_dir(folder).unwrap();
        files.map(|it| it.unwrap().path()).collect()
    }

    /// An edited picture is another one under the same id.
    #[test]
    fn an_edit_leaves_nothing_of_the_picture_before() {
        let directory = tempfile::tempdir().unwrap();
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        let mut entry = store.insert("image/png", &picture(400)).unwrap();
        for (width, annotated) in [(410, false), (420, true)] {
            backend.thumbnail_sync(&entry.id, None, 64).unwrap();
            assert_eq!(files_in(directory.path().join("cache/thumbnails")).len(), 1);
            if annotated {
                let edited = directory.path().join("edited.png");
                super::write_private(&edited, &picture(width)).unwrap();
                super::apply_annotation(&backend, &entry.id, entry.revision, &edited, 1 << 26)
                    .unwrap();
            } else {
                backend
                    .replace_sync(&entry.id, entry.revision, "image/png", &picture(width))
                    .unwrap();
            }
            let left = files_in(directory.path().join("cache/thumbnails"));
            assert!(left.is_empty(), "{annotated}: {left:?}");
            entry = store.summary(&entry.id, None).unwrap();
        }

        // If something cannot be removed, everything else still is, and the answer says so.
        let contents = directory.path().join("store/history.db-contents");
        let mut stuck = files_in(contents.clone());
        assert_eq!(stuck.len(), 1);
        let stuck = stuck.remove(0);
        std::fs::remove_file(&stuck).unwrap();
        std::fs::create_dir(&stuck).unwrap();
        backend.thumbnail_sync(&entry.id, None, 64).unwrap_err();
        let thumbnails = directory.path().join("cache/thumbnails");
        let thumbnail = thumbnails.join(format!("{}-{}-64.png", entry.id, entry.revision));
        std::fs::write(&thumbnail, b"made-up").unwrap();
        let replaced = backend
            .replace_sync(&entry.id, entry.revision, "image/png", &picture(430))
            .unwrap();
        assert!(!thumbnail.exists());
        let message = replaced.publication_message;
        assert!(message.contains("content before"), "{message}");
        entry = replaced.entry.entry;
        // The second file goes, although the first still cannot.
        backend.remove_entry(&entry.id, None).unwrap_err();
        assert_eq!(files_in(contents.clone()), std::slice::from_ref(&stuck));
        std::fs::remove_dir(&stuck).unwrap();
        std::fs::write(&stuck, b"made-up").unwrap();
        store.insert("text/plain", b"made-up").unwrap();
        assert!(files_in(contents).is_empty());
        store.shutdown().unwrap();
    }

    /// The rows are gone first, so whatever fails after that is no failed deletion.
    #[test]
    fn a_deletion_removes_all_copies_it_can_and_says_that_it_happened() {
        let directory = tempfile::tempdir().unwrap();
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        for many in [false, true] {
            for broken in ["content", "thumbnail"] {
                let entry = store.insert("image/png", &picture(400)).unwrap();
                let thumbnail = backend.thumbnail_sync(&entry.id, None, 64).unwrap().path;
                let thumbnail = std::path::PathBuf::from(thumbnail.reveal_secret());
                let contents = directory.path().join("store/history.db-contents");
                let content = files_in(contents).remove(0);
                let (stuck, other) = if broken == "content" {
                    (&content, &thumbnail)
                } else {
                    (&thumbnail, &content)
                };
                std::fs::remove_file(stuck).unwrap();
                std::fs::create_dir(stuck).unwrap();
                let deleted = if many {
                    backend.remove_entries(&[crate::backend::EntryTarget {
                        opaque_id: entry.id.clone(),
                        expected_revision: entry.revision,
                    }])
                } else {
                    backend.remove_entry(&entry.id, None)
                };
                let error = deleted.unwrap_err().to_string();
                assert!(error.contains("deleted, but"), "{broken}: {error}");
                assert!(store.summary(&entry.id, None).is_err());
                assert!(!other.exists(), "{broken}");
                std::fs::remove_dir(stuck).unwrap();
            }
        }
        store.shutdown().unwrap();
    }

    /// The edit is committed by then, so this is told along with it.
    #[test]
    fn an_edit_says_that_a_copy_of_the_content_before_is_left() {
        let directory = tempfile::tempdir().unwrap();
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        let large = "made-up ".repeat(20_000);
        let entry = store.insert("text/plain", large.as_bytes()).unwrap();
        let contents = directory.path().join("store/history.db-contents");
        let content = files_in(contents).remove(0);
        std::fs::remove_file(&content).unwrap();
        std::fs::create_dir(&content).unwrap();
        let edited = backend
            .replace_sync(&entry.id, entry.revision, "text/plain", b"made-up new")
            .unwrap();
        assert_eq!(edited.entry.entry.preview, "made-up new");
        let left = ". A copy of the content before is left, which is tried again: ";
        let message = edited.publication_message;
        assert!(message.contains(left), "{message}");
        store.shutdown().unwrap();
    }

    /// Whatever cannot be removed, everything else is.
    #[test]
    fn a_wipe_and_a_start_clean_every_place_even_if_one_fails() {
        for broken in [
            "cache",
            "run/clip-daemon",
            "images",
            "store/history.db-contents",
        ] {
            let directory = tempfile::tempdir().unwrap();
            let backend = made_up(directory.path());
            let store = backend.store().unwrap();
            let png = picture(5);
            let entry = store.insert("image/png", &png).unwrap();
            let thumbnail = backend.thumbnail_sync(&entry.id, None, 64).unwrap().path;
            let staged = backend
                .stage_annotation(&entry.id, None, 1 << 20)
                .unwrap()
                .input;
            let content = super::resolved_content("image/png", &png, 1 << 20);
            let image = {
                let image = super::prepare_image_file(&backend, &content, &png).unwrap();
                let registry = backend.artifact_registry().unwrap();
                registry
                    .register(&image, &entry.id, "image/png", &png)
                    .unwrap();
                image.into_owned()
            };
            let places = [
                ("cache", std::path::PathBuf::from(thumbnail.reveal_secret())),
                ("run/clip-daemon", staged),
                ("images", image),
            ];
            let large = "made-up ".repeat(20_000);
            store.insert("text/plain", large.as_bytes()).unwrap();
            // What stands in the way: a file where a folder should be, a folder that nobody
            // may change, or a folder where a content file was.
            let place = directory.path().join(broken);
            let may = |mode| {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&place, std::fs::Permissions::from_mode(mode)).unwrap();
            };
            if broken == "images" {
                may(0o500);
            } else if broken == "store/history.db-contents" {
                let content = files_in(place.clone()).remove(0);
                std::fs::remove_file(&content).unwrap();
                std::fs::create_dir(&content).unwrap();
            } else {
                std::fs::rename(&place, place.with_extension("aside")).unwrap();
                std::fs::write(&place, b"not a folder").unwrap();
            }
            let wiped = backend.wipe_entries().unwrap();
            assert!(wiped.message.contains("is wiped, but"), "{}", wiped.message);
            let error = wiped.warning.unwrap();
            if broken == "images" {
                // By name, and with the reason.
                let image = places[2].1.to_str().unwrap();
                assert!(error.contains(&format!("are left: {image} (")), "{error}");
            } else {
                assert!(error.contains("is left"), "{error}");
            }
            for (name, file) in &places {
                assert_eq!(
                    file.exists(),
                    broken == "images" && *name == broken,
                    "{broken}: {name}"
                );
            }
            if broken == "images" {
                may(0o700);
            }
            store.shutdown().unwrap();
            if broken == "run/clip-daemon" {
                // The same for what a crash left, at the next start.
                let left = &places[0].1;
                std::fs::create_dir_all(left.parent().unwrap()).unwrap();
                std::fs::write(left, b"made-up").unwrap();
                drop((store, backend));
                made_up(directory.path());
                assert!(!left.exists());
            }
        }
    }

    /// It shows the content before, unless another entry is a link to it.
    #[test]
    fn a_generated_image_goes_when_its_entry_was_edited() {
        let directory = tempfile::tempdir().unwrap();
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        for linked in [false, true] {
            let png = picture(5 + u32::from(linked));
            let entry = store.insert("image/png", &png).unwrap();
            let content = super::resolved_content("image/png", &png, 1 << 20);
            let image = super::prepare_image_file(&backend, &content, &png).unwrap();
            let registry = backend.artifact_registry().unwrap();
            registry
                .register(&image, &entry.id, "image/png", &png)
                .unwrap();
            if linked {
                let link = url::Url::from_file_path(&image).unwrap();
                store
                    .insert("text/uri-list", link.as_str().as_bytes())
                    .unwrap();
            }
            let now = std::time::Duration::ZERO;
            backend.reconcile_artifacts(now).unwrap();
            assert!(image.exists());
            backend
                .replace_sync(&entry.id, entry.revision, "text/plain", b"made-up")
                .unwrap();
            backend.reconcile_artifacts(now).unwrap();
            assert_eq!(image.exists(), linked);
        }
        store.shutdown().unwrap();
    }

    /// Whoever wipes means everything that was ever copied, not only what is shown now.
    #[test]
    fn a_wipe_takes_along_what_a_reset_moved_aside() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("store");
        let path = folder.join("history.db");
        let large = "made-up ".repeat(20_000);
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        store.insert("text/plain", large.as_bytes()).unwrap();
        store.shutdown().unwrap();
        drop((store, backend));
        let aside = crate::history_store::HistoryStore::reset(&path).unwrap();
        assert!(aside.unwrap().exists());
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        store.insert("text/plain", large.as_bytes()).unwrap();
        // More of them, one that cannot be removed, and what only looks like one.
        let elsewhere = directory.path().join("elsewhere");
        std::fs::create_dir(&elsewhere).unwrap();
        std::fs::write(elsewhere.join("kept"), b"not ours").unwrap();
        let make = |name: &str| {
            let place = folder.join(name);
            std::fs::create_dir(&place).unwrap();
            std::fs::write(place.join("made-up"), b"made-up").unwrap();
            place
        };
        let stuck = make("history.db.reset-7-contents");
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o500)).unwrap();
        make("history.db.reset-8-contents");
        for name in ["reset-8", "reset-8-wal", "reset-8-journal"] {
            std::fs::write(folder.join(format!("history.db.{name}")), b"made-up").unwrap();
        }
        let link = folder.join("history.db.reset-9-contents");
        std::os::unix::fs::symlink(&elsewhere, link).unwrap();
        let others = [
            "history.db.reset-",
            "history.db.reset-8.txt",
            "history.db.reset-8a",
        ];
        for name in others {
            std::fs::write(folder.join(name), b"not ours").unwrap();
        }
        let left = || {
            let mut left = files_in(folder.clone());
            left.retain(|it| it.to_str().unwrap().contains("reset"));
            left.sort();
            left
        };
        let expected = |more: &[&std::path::PathBuf]| {
            let mut all: Vec<_> = others.iter().map(|it| folder.join(it)).collect();
            all.extend(more.iter().map(|it| it.to_path_buf()));
            all.sort();
            all
        };
        let wiped = backend.wipe_entries().unwrap();
        assert!(wiped.message.contains("is wiped, but"), "{}", wiped.message);
        let error = wiped.warning.unwrap();
        assert!(error.contains("is left"), "{error}");
        assert!(error.contains("reset-7-contents"), "{error}");
        assert_eq!(store.artifacts().unwrap(), []);
        assert_eq!(left(), expected(&[&stuck]));
        // The next one tries again.
        std::fs::set_permissions(&stuck, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert_eq!(backend.wipe_entries().unwrap().warning, None);
        assert_eq!(left(), expected(&[]));
        assert!(elsewhere.join("kept").exists());
        store.shutdown().unwrap();
    }

    /// The record of a picture names its entry and the digest of what was in it, so it goes
    /// with the picture, and is not only marked as free in the new file.
    #[test]
    fn a_wipe_leaves_no_trace_of_the_pictures_it_removed() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("store");
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        let registry = backend.artifact_registry().unwrap();
        let generate = |width| {
            let png = picture(width);
            let entry = store.insert("image/png", &png).unwrap();
            let content = super::resolved_content("image/png", &png, 1 << 20);
            let image = super::prepare_image_file(&backend, &content, &png).unwrap();
            registry
                .register(&image, &entry.id, "image/png", &png)
                .unwrap();
            let path = image.to_str().unwrap();
            let record = store.artifact_get(path).unwrap().unwrap();
            [entry.id, path.to_owned(), record.image_identity]
        };
        let traces = |of: &[String; 3]| {
            let files = files_in(folder.clone())
                .into_iter()
                .filter(|it| it.is_file());
            let bytes: Vec<u8> = files.flat_map(|it| std::fs::read(it).unwrap()).collect();
            of.clone().map(|trace| {
                let trace = regex::bytes::Regex::new(&regex::escape(&trace)).unwrap();
                trace.is_match(&bytes)
            })
        };
        let (gone, kept) = (generate(5), generate(6));
        assert_eq!(traces(&gone), [true; 3]);
        // A picture that stays keeps its record, so that it can go later.
        let second = directory.path().join("second name");
        std::fs::hard_link(&kept[1], &second).unwrap();
        assert!(backend.wipe_entries().unwrap().warning.is_some());
        assert_eq!((traces(&gone), traces(&kept)), ([false; 3], [true; 3]));
        std::fs::remove_file(second).unwrap();
        assert_eq!(backend.wipe_entries().unwrap().warning, None);
        assert_eq!(traces(&kept), [false; 3]);
        store.shutdown().unwrap();
        assert_eq!((traces(&gone), traces(&kept)), ([false; 3], [false; 3]));
    }

    /// Nor does one that was killed when the history was empty and the pictures still there.
    #[test]
    fn the_start_after_a_killed_wipe_removes_every_trace_of_the_pictures() {
        let directory = tempfile::tempdir().unwrap();
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        let png = picture(5);
        let entry = store.insert("image/png", &png).unwrap();
        let content = super::resolved_content("image/png", &png, 1 << 20);
        let image = super::prepare_image_file(&backend, &content, &png).unwrap();
        let registry = backend.artifact_registry().unwrap();
        registry
            .register(&image, &entry.id, "image/png", &png)
            .unwrap();
        store.wipe().unwrap();
        store.shutdown().unwrap();
        drop((registry, store, backend));
        let id = regex::bytes::Regex::new(&entry.id).unwrap();
        let file = directory.path().join("store/history.db");
        assert!(image.exists() && id.is_match(&std::fs::read(&file).unwrap()));
        let backend = made_up(directory.path());
        assert!(!image.exists());
        backend.store().unwrap().shutdown().unwrap();
        assert!(!id.is_match(&std::fs::read(&file).unwrap()));
    }

    /// Whatever a mark says: what is in the history by then is not from before the wipe.
    #[test]
    fn to_finish_a_wipe_removes_no_entry() {
        let directory = tempfile::tempdir().unwrap();
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        let png = picture(5);
        let entry = store.insert("image/png", &png).unwrap();
        let content = super::resolved_content("image/png", &png, 1 << 20);
        let image = super::prepare_image_file(&backend, &content, &png).unwrap();
        let registry = backend.artifact_registry().unwrap();
        registry
            .register(&image, &entry.id, "image/png", &png)
            .unwrap();
        store.wipe().unwrap();
        let since = store.insert("text/plain", b"made-up").unwrap();
        backend.finish_wipe().unwrap();
        assert!(!image.exists());
        assert_eq!(store.unfinished().unwrap(), None);
        assert_eq!(store.get(&since.id, None).unwrap().bytes(), b"made-up");
        store.shutdown().unwrap();
    }

    /// Until it is decided that the history goes, nothing goes.
    #[test]
    fn a_wipe_that_fails_early_has_removed_nothing() {
        let directory = tempfile::tempdir().unwrap();
        let folder = directory.path().join("store");
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        let entry = store.insert("image/png", &picture(400)).unwrap();
        let thumbnail = backend.thumbnail_sync(&entry.id, None, 64).unwrap().path;
        let staged = backend.stage_annotation(&entry.id, None, 1 << 26).unwrap();
        std::fs::write(folder.join("history.db.reset-1"), b"made-up").unwrap();
        // Something has the name that the new history gets when it is decided.
        let taken = ["history.db-ready", "history.db-wiped"].map(|it| folder.join(it));
        for taken in &taken {
            std::fs::create_dir(taken).unwrap();
            std::fs::write(taken.join("made-up"), b"made-up").unwrap();
        }
        let error = backend.wipe_entries().unwrap_err();
        assert!(!error.is_uncertain(), "{error}");
        assert!(folder.join("history.db.reset-1").exists());
        assert!(!folder.join("history.db-new").exists());
        assert!(std::path::Path::new(thumbnail.reveal_secret()).exists() && staged.input.exists());
        // The history goes on, and can be wiped once nothing is in the way.
        assert_eq!(store.get(&entry.id, None).unwrap().bytes(), picture(400));
        store.insert("text/plain", b"later").unwrap();
        for taken in &taken {
            std::fs::remove_dir_all(taken).unwrap();
        }
        assert_eq!(backend.wipe_entries().unwrap().warning, None);
        assert!(!folder.join("history.db.reset-1").exists());
        assert!(
            !std::path::Path::new(thumbnail.reveal_secret()).exists() && !staged.input.exists()
        );
        assert!(store.summary(&entry.id, None).is_err());
        store.shutdown().unwrap();
    }

    /// A kill in the middle of a wipe: the history is gone, but not yet a generated image,
    /// which is too young to be removed at the next start. Nothing is written after that.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_generated_image_of_a_wiped_history_goes_without_another_change() {
        let directory = tempfile::tempdir().unwrap();
        let backend = made_up(directory.path());
        let store = backend.store().unwrap();
        let png = picture(5);
        let entry = store.insert("image/png", &png).unwrap();
        let content = super::resolved_content("image/png", &png, 1 << 20);
        let image = super::prepare_image_file(&backend, &content, &png).unwrap();
        let registry = backend.artifact_registry().unwrap();
        store.wipe().unwrap();
        registry
            .register(&image, &entry.id, "image/png", &png)
            .unwrap();
        // The store refuses everything for a moment too, which is not the end either.
        let held = store.refuse();
        let grace = std::time::Duration::from_secs(1);
        let janitor = tokio::spawn(backend.clone().maintain(grace));
        tokio::time::sleep(std::time::Duration::from_millis(300)).await;
        assert!(!janitor.is_finished());
        drop(held);
        let start = std::time::Instant::now();
        while image.exists() {
            assert!(start.elapsed().as_secs() < 60);
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
        store.shutdown().unwrap();
        janitor.await.unwrap();
    }

    /// Nothing made from an entry is readable for others. This looks when all is written.
    #[test]
    fn new_folders_and_the_files_in_them_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let directory = tempfile::tempdir().unwrap();
        // As they are on a desktop where the daemon runs for the first time.
        let root = directory.path().join("home");
        std::fs::create_dir(&root).unwrap();
        std::fs::set_permissions(&root, std::fs::Permissions::from_mode(0o755)).unwrap();
        let backend = made_up(&root.join("new"));
        let store = backend.store().unwrap();
        let png = picture(5);
        let entry = store.insert("image/png", &png).unwrap();
        backend.stage_annotation(&entry.id, None, 1 << 20).unwrap();
        let content = super::resolved_content("image/png", &png, 1 << 20);
        super::prepare_image_file(&backend, &content, &png).unwrap();
        backend.thumbnail_sync(&entry.id, None, 64).unwrap();

        let mut folders = vec![root.join("new")];
        while let Some(folder) = folders.pop() {
            let mode = |path: &std::path::Path| {
                std::fs::metadata(path).unwrap().permissions().mode() & 0o777
            };
            assert_eq!(mode(&folder), 0o700, "{}", folder.display());
            for path in files_in(folder) {
                if path.is_dir() {
                    folders.push(path);
                } else {
                    assert_eq!(mode(&path), 0o600, "{}", path.display());
                }
            }
        }
        // What a kill in the middle of a thumbnail leaves is in nobody's way, and goes with
        // its entry.
        let thumbnails = root.join("new/cache/thumbnails");
        let thumbnail = files_in(thumbnails.clone()).remove(0);
        let part = thumbnail.with_extension("png.part");
        std::fs::remove_file(&thumbnail).unwrap();
        std::fs::write(&part, b"cut off").unwrap();
        backend.thumbnail_sync(&entry.id, None, 64).unwrap();
        assert_eq!(files_in(thumbnails.clone()), [thumbnail]);
        std::fs::write(&part, b"cut off").unwrap();
        backend.remove_entry(&entry.id, None).unwrap();
        assert!(files_in(thumbnails).is_empty());
        store.shutdown().unwrap();
    }

    #[test]
    fn staging_never_overwrites_or_removes_an_existing_file() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("edit");
        super::write_private(&path, b"original").unwrap();
        assert!(super::write_private(&path, b"replacement").is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"original");
    }
}

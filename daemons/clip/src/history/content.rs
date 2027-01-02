//! Bounded image decoding and semantic file/image interpretation, independent of storage.
use super::{
    HistoryBackend, MAX_DETAILS_BYTES,
    operation::{private_directory, private_file},
};
use crate::{
    Config,
    backend::{
        BackendErrorKind, BackendResult, MAX_FILES, MAX_WAYLAND_SELECTION_BYTES,
        invalid_data as invalid_entry, operation_error,
    },
    classification::classify,
    history_store::StoredEntry,
    model::{
        EntryDetails, EntryKind, EntryThumbnail, FilePreview, FileSelectionOperation,
        ImageMetadata, that_fit,
    },
    selection::{file_word, read_path},
};
use clip_api::params::FilePath;
use image::{DynamicImage, ImageReader, Limits};
use sha2::{Digest, Sha256};
use shelllist_daemon_core::socket::Secret;
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Seek, Write},
    path::{Path, PathBuf},
};
use url::Url;
pub(crate) const MAX_THUMBNAIL_BYTES: u64 = 32 * 1024 * 1024;
const MAX_IMAGE_DIMENSION: u32 = 16_384;
const MAX_DECODED_IMAGE_BYTES: u64 = 128 * 1024 * 1024;

impl HistoryBackend {
    pub(super) fn thumbnail_sync(
        &self,
        id: &str,
        expected: Option<u64>,
        edge: u32,
    ) -> BackendResult<EntryThumbnail> {
        let summary = self.store()?.summary(id, expected)?;
        let edge = edge.clamp(32, 1024);
        let path = thumbnail_directory(cache_dir(&self.config)?)?
            .join(format!("{}-{}-{edge}.png", summary.id, summary.revision));
        let (width, height) = match cached_dimensions(&path) {
            Some(dimensions) => dimensions,
            // Only now is the picture read, which may have 64 MiB.
            None => {
                let stored = self.selected(id, Some(summary.revision))?;
                let content =
                    ResolvedContent::resolve(&stored.mime, stored.bytes(), MAX_THUMBNAIL_BYTES);
                write_thumbnail(&stored, &content, edge, &path)?
            }
        };
        Ok(EntryThumbnail {
            entry_id: summary.id,
            revision: summary.revision,
            path: FilePath::new(path),
            width,
            height,
        })
    }

    /// Remove the thumbnails of entries that are no more, or that have another content by now.
    pub(super) fn remove_lost_thumbnails(&self) -> BackendResult<()> {
        let Some(cache) = &self.config.cache_dir else {
            return Ok(());
        };
        let files = match fs::read_dir(cache.join("thumbnails")) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            files => files.map_err(operation_error)?,
        };
        let store = self.store()?;
        let lost = |file: io::Result<fs::DirEntry>| {
            let file = file.map_err(operation_error)?;
            let name = file.file_name();
            let Some((id, revision)) = name.to_str().and_then(thumbnail_of) else {
                return Ok(());
            };
            match store.summary(id, Some(revision)) {
                Err(error)
                    if matches!(
                        error.kind,
                        BackendErrorKind::NotFound | BackendErrorKind::Stale
                    ) =>
                {
                    fs::remove_file(file.path()).map_err(operation_error)
                }
                found => found.map(drop),
            }
        };
        // The first failure is reported, and the others are removed all the same.
        files.map(lost).fold(Ok(()), BackendResult::and)
    }
}

/// Decode the entry's image and cache a private PNG thumbnail at `path`.
fn write_thumbnail(
    stored: &StoredEntry,
    content: &ResolvedContent<'_>,
    edge: u32,
    path: &Path,
) -> BackendResult<(u32, u32)> {
    let image = match content.image() {
        Some(ResolvedImage::Inline { .. }) if stored.summary.byte_size <= MAX_THUMBNAIL_BYTES => {
            decode_image(io::Cursor::new(stored.bytes()))?
        }
        Some(ResolvedImage::LocalFile(source)) => {
            let bytes = read_path(&source.path, MAX_THUMBNAIL_BYTES)?;
            decode_image(io::Cursor::new(bytes))?
        }
        _ => return Err(invalid_entry("Clipboard entry cannot be thumbnailed")),
    };
    let thumbnail = image.thumbnail(edge, edge);
    let mut png = io::Cursor::new(Vec::new());
    thumbnail
        .write_to(&mut png, image::ImageFormat::Png)
        .map_err(|_| invalid_entry("Clipboard thumbnail could not be written"))?;
    write_whole(path, png.get_ref())?;
    Ok((thumbnail.width(), thumbnail.height()))
}

/// Write a private file under another name first, so that it is never there in part.
fn write_whole(path: &Path, bytes: &[u8]) -> BackendResult<()> {
    let part = path.with_extension("png.part");
    let written = match fs::remove_file(&part) {
        Err(error) if error.kind() != io::ErrorKind::NotFound => Err(operation_error(error)),
        _ => private_file(&part).and_then(|mut file| {
            file.write_all(bytes)
                .and_then(|()| fs::rename(&part, path))
                .map_err(operation_error)
        }),
    };
    written.inspect_err(|_| {
        let _ = fs::remove_file(&part);
    })
}

/// It cannot fail: an edit is done by the time that its answer is made.
pub(super) fn entry_details(stored: StoredEntry, max_text_bytes: usize) -> EntryDetails {
    let content = stored.bytes();
    let limit = max_text_bytes.min(MAX_DETAILS_BYTES);
    let truncated = content.len() > limit;
    let mut bytes = &content[..content.len().min(limit)];
    let text = match std::str::from_utf8(bytes) {
        Ok(text) => Some(Secret::new(text.to_owned())),
        // A cut inside a multi-byte character leaves only an incomplete final
        // sequence; keep the valid prefix instead of reporting non-UTF-8 text.
        Err(error) if truncated && error.error_len().is_none() => {
            bytes = &bytes[..error.valid_up_to()];
            std::str::from_utf8(bytes)
                .ok()
                .map(|text| Secret::new(text.to_owned()))
        }
        Err(_) => None,
    };
    let content = ResolvedContent::resolve(&stored.mime, bytes, MAX_THUMBNAIL_BYTES);
    let image = content.image_metadata();
    let files = that_fit(content.into_files());
    let named = files_named(&stored.mime, bytes);
    EntryDetails {
        text,
        image,
        files_left_out: u32::try_from(named.saturating_sub(files.len())).unwrap_or(u32::MAX),
        files,
        preview_truncated: truncated,
        entry: stored.summary,
    }
}

pub(crate) struct LocalImageSource {
    pub path: PathBuf,
    pub mime: &'static str,
    pub dimensions: ImageMetadata,
}
impl LocalImageSource {
    pub fn identity(&self) -> Option<String> {
        if !self.path.symlink_metadata().ok()?.is_file() {
            return None;
        }
        let bytes = read_path(&self.path, MAX_WAYLAND_SELECTION_BYTES).ok()?;
        Some(image_identity(self.mime, &bytes))
    }
}
pub(crate) struct ResolvedContent<'a> {
    stored_mime: &'a str,
    kind: EntryKind,
    files: Vec<FilePreview>,
    image: Option<ResolvedImage>,
}
pub(crate) enum ResolvedImage {
    Inline {
        mime: &'static str,
        dimensions: Option<ImageMetadata>,
    },
    LocalFile(LocalImageSource),
}
impl<'a> ResolvedContent<'a> {
    pub fn resolve(stored_mime: &'a str, bytes: &[u8], max_file_bytes: u64) -> Self {
        let stored_mime = if stored_mime.is_empty() {
            "text/plain"
        } else {
            stored_mime
        };
        if let Some(mime) = detected_image_mime(bytes) {
            return Self {
                stored_mime,
                kind: EntryKind::Image,
                files: Vec::new(),
                image: Some(ResolvedImage::Inline {
                    mime,
                    dimensions: image_dimensions(bytes),
                }),
            };
        }
        let semantic_mime = canonical_mime(stored_mime);
        let files = parse_files(semantic_mime, bytes);
        let local_image = local_image_source_from_files(&files, max_file_bytes);
        let kind = if local_image.is_some() {
            EntryKind::Image
        } else {
            classify(semantic_mime, bytes)
        };
        Self {
            stored_mime,
            kind,
            files,
            image: local_image.map(ResolvedImage::LocalFile),
        }
    }
    pub fn kind(&self) -> EntryKind {
        self.kind
    }
    pub fn mime(&self) -> &str {
        match &self.image {
            Some(ResolvedImage::Inline { mime, .. }) => mime,
            Some(ResolvedImage::LocalFile(source)) => source.mime,
            None => self.stored_mime,
        }
    }
    fn into_files(mut self) -> Vec<FilePreview> {
        self.files.truncate(MAX_FILES);
        self.files
    }
    fn image_metadata(&self) -> Option<ImageMetadata> {
        match &self.image {
            Some(ResolvedImage::Inline { dimensions, .. }) => *dimensions,
            Some(ResolvedImage::LocalFile(source)) => Some(source.dimensions),
            None => None,
        }
    }
    pub fn image(&self) -> Option<&ResolvedImage> {
        self.image.as_ref()
    }
    pub fn into_local_image(self) -> Option<LocalImageSource> {
        match self.image {
            Some(ResolvedImage::LocalFile(source)) => Some(source),
            _ => None,
        }
    }
    pub fn local_image(&self) -> Option<&LocalImageSource> {
        match &self.image {
            Some(ResolvedImage::LocalFile(source)) => Some(source),
            _ => None,
        }
    }
}

pub(crate) fn detected_image_mime(bytes: &[u8]) -> Option<&'static str> {
    image::guess_format(bytes)
        .ok()
        .map(|format| format.to_mime_type())
}
fn cached_dimensions(path: &Path) -> Option<(u32, u32)> {
    ImageReader::open(path)
        .and_then(image_reader)
        .ok()?
        .into_dimensions()
        .ok()
}
fn decode_image<R: BufRead + Seek>(source: R) -> BackendResult<DynamicImage> {
    image_reader(ImageReader::new(source))
        .map_err(|_| invalid_entry("Clipboard image format is invalid"))?
        .decode()
        .map_err(|_| invalid_entry("Clipboard image could not be decoded"))
}
/// Edited output must be a regular, bounded PNG that fully decodes.
pub(super) fn read_edited_image(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    if !path.symlink_metadata().is_ok_and(|metadata| {
        metadata.is_file() && metadata.len() <= max_bytes.min(MAX_THUMBNAIL_BYTES)
    }) {
        return None;
    }
    let bytes = read_path(path, max_bytes.min(MAX_THUMBNAIL_BYTES)).ok()?;
    let reader = image_reader(ImageReader::new(io::Cursor::new(&bytes))).ok()?;
    (reader.format() == Some(image::ImageFormat::Png) && reader.decode().is_ok()).then_some(bytes)
}
fn image_reader<R: BufRead + Seek>(reader: ImageReader<R>) -> io::Result<ImageReader<R>> {
    let mut reader = reader.with_guessed_format()?;
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_IMAGE_DIMENSION);
    limits.max_image_height = Some(MAX_IMAGE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODED_IMAGE_BYTES);
    reader.limits(limits);
    Ok(reader)
}
/// The addresses of files in a content of this type, and what is to become of the files.
fn addresses(mime: &str, bytes: &[u8]) -> (FileSelectionOperation, impl Iterator<Item = Url>) {
    let names_files = matches!(
        mime,
        "text/uri-list" | "x-special/gnome-copied-files" | "text/plain"
    );
    let text = std::str::from_utf8(bytes).ok().filter(|_| names_files);
    let text = text.unwrap_or_default();
    let mut lines = text
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'));
    use FileSelectionOperation::{Copy, Cut};
    let operation = if mime == "x-special/gnome-copied-files" {
        lines
            .next()
            .filter(|word| *word == file_word(Cut))
            .map_or(Copy, |_| Cut)
    } else {
        Copy
    };
    // Plain text is prose unless a line is explicitly a file URI: any `word:`
    // prefix would otherwise parse as a URL with an arbitrary scheme.
    let file_scheme_only = mime == "text/plain";
    let addresses = lines
        .filter_map(|uri| Url::parse(uri).ok())
        .filter(move |url| !file_scheme_only || url.scheme() == "file");
    (operation, addresses)
}
fn parse_files(mime: &str, bytes: &[u8]) -> Vec<FilePreview> {
    let (operation, addresses) = addresses(mime, bytes);
    // Inspect enough valid URIs to distinguish a single-image selection from
    // a longer file list, even when invalid lines precede later references.
    addresses
        .take(MAX_FILES + 1)
        .map(|url| file_preview(url, operation))
        .collect()
}
/// How many files there are in it, also beyond those that are looked at.
fn files_named(stored_mime: &str, bytes: &[u8]) -> usize {
    if detected_image_mime(bytes).is_some() {
        return 0;
    }
    let mime = if stored_mime.is_empty() {
        "text/plain"
    } else {
        stored_mime
    };
    addresses(canonical_mime(mime), bytes).1.count()
}
fn file_preview(url: Url, operation: FileSelectionOperation) -> FilePreview {
    let local_path = url.to_file_path().ok();
    let display_name = local_path
        .as_deref()
        .and_then(Path::file_name)
        .map(|name| name.to_string_lossy().into_owned())
        .or_else(|| {
            url.path_segments()
                .and_then(Iterator::last)
                .filter(|name| !name.is_empty())
                .map(str::to_owned)
        })
        .unwrap_or_else(|| "File".into());
    FilePreview {
        exists: local_path.is_some_and(|path| path.exists()),
        uri: Secret::new(url.into()),
        display_name: Secret::new(display_name),
        operation,
    }
}
fn canonical_mime(mime: &str) -> &str {
    const ALIASES: [(&str, &str); 6] = [
        ("image/x-png", "image/png"),
        ("image/jpg", "image/jpeg"),
        ("image/pjpeg", "image/jpeg"),
        (
            "application/x-gnome-copied-files",
            "x-special/gnome-copied-files",
        ),
        ("text/x-uri", "text/uri-list"),
        ("text/x-uri-list", "text/uri-list"),
    ];
    let essence = mime.split(';').next().unwrap_or(mime).trim();
    ALIASES
        .iter()
        .find_map(|(alias, canonical)| essence.eq_ignore_ascii_case(alias).then_some(*canonical))
        .unwrap_or(essence)
}
pub(crate) fn image_identity(mime: &str, bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(b"clip-daemon:resolved-image:v1:");
    hasher.update(canonical_mime(mime).as_bytes());
    hasher.update((bytes.len() as u64).to_le_bytes());
    hasher.update(bytes);
    hex::encode(hasher.finalize())
}
fn local_image_source_from_files(
    files: &[FilePreview],
    max_bytes: u64,
) -> Option<LocalImageSource> {
    let [file] = files else { return None };
    let path = Url::parse(file.uri.reveal_secret())
        .ok()?
        .to_file_path()
        .ok()?;
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > max_bytes {
        return None;
    }
    let file = File::open(&path).ok()?;
    let reader = image_reader(ImageReader::new(BufReader::new(file))).ok()?;
    let mime = reader.format()?.to_mime_type();
    let (width, height) = reader.into_dimensions().ok()?;
    Some(LocalImageSource {
        path,
        mime,
        dimensions: ImageMetadata { width, height },
    })
}
fn image_dimensions(bytes: &[u8]) -> Option<ImageMetadata> {
    let (width, height) = image_reader(ImageReader::new(io::Cursor::new(bytes)))
        .ok()?
        .into_dimensions()
        .ok()?;
    Some(ImageMetadata { width, height })
}
pub(super) fn clear_cache(config: &Config) -> BackendResult<()> {
    let Some(cache) = &config.cache_dir else {
        return Ok(());
    };
    match fs::remove_dir_all(cache) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(_) => Err(operation_error("Clipboard cache could not be cleared")),
    }
}
fn thumbnail_directory(cache: &Path) -> BackendResult<PathBuf> {
    let directory = cache.join("thumbnails");
    let directory = private_directory(directory)
        .map_err(|_| operation_error("Clipboard thumbnail cache is unavailable"))?;
    prune_thumbnail_cache(&directory);
    Ok(directory)
}
/// Bound disposable thumbnails without loading history IDs or deleting URI targets.
fn prune_thumbnail_cache(directory: &Path) {
    let Ok(entries) = fs::read_dir(directory) else {
        return;
    };
    let mut cached: Vec<_> = entries
        .take(1024)
        .filter_map(Result::ok)
        .filter_map(|entry| {
            thumbnail_of(entry.file_name().to_str()?)?;
            let metadata = entry.path().symlink_metadata().ok()?;
            metadata
                .is_file()
                .then(|| (metadata.modified().ok(), entry.path()))
        })
        .collect();
    cached.sort_by_key(|(modified, _)| *modified);
    let excess = cached.len().saturating_sub(255);
    for (_, path) in cached.into_iter().take(excess) {
        let _ = fs::remove_file(path);
    }
}

/// The entry of a thumbnail and its revision, from the names that `thumbnail_sync` writes,
/// `entry-<uuid>-<revision>-<edge>.png`, or from one that was not finished.
fn thumbnail_of(name: &str) -> Option<(&str, u64)> {
    let whole = name.strip_suffix(".part").unwrap_or(name);
    let parts = whole.strip_prefix("entry-")?.strip_suffix(".png")?;
    uuid::Uuid::parse_str(parts.get(..36)?).ok()?;
    let (revision, edge) = parts.get(37..)?.split_once('-')?;
    edge.parse::<u32>().ok()?;
    Some((name.get(.."entry-".len() + 36)?, revision.parse().ok()?))
}

fn cache_dir(config: &Config) -> BackendResult<&Path> {
    let directory = config.cache_dir.as_deref();
    directory.ok_or_else(|| operation_error("Clipboard cache directory is unavailable"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use shelllist_daemon_core::api::Call as _;
    #[test]
    fn cache_pruning_only_matches_generated_thumbnail_names() {
        let id = "0b8f2c1e-6d4a-4c1b-9a7e-3f5d2e1c0a9b";
        assert!(thumbnail_of(&format!("entry-{id}-7-512.png")).is_some());
        for name in [
            format!("entry-{id}-7-512.jpg"),
            format!("entry-{id}-7.png"),
            format!("entry-{id}-x-512.png"),
            format!("entry-{id}-7-99999999999.png"),
            format!("thumb-{id}-7-512.png"),
            "entry-not-a-uuid-at-all-but-long-enough-7-512.png".into(),
            "entry-.png".into(),
        ] {
            assert!(thumbnail_of(&name).is_none(), "{name}");
        }
    }
    #[test]
    fn edited_images_must_fully_decode() {
        use image::ImageFormat::{Gif, Jpeg, Png, Tiff};
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("image.png");
        for (format, width, valid) in [
            (Jpeg, 2, false),
            (Gif, 2, false),
            (Tiff, 2, false),
            (Png, 16_385, false),
            (Png, 2, true),
        ] {
            image::RgbImage::new(width, 2)
                .save_with_format(&path, format)
                .unwrap();
            let bytes = read_edited_image(&path, MAX_THUMBNAIL_BYTES);
            assert_eq!(bytes.is_some(), valid);
            if let Some(bytes) = bytes {
                assert_eq!(bytes, fs::read(&path).unwrap());
                fs::write(&path, b"changed after validation").unwrap();
                assert!(image::load_from_memory(&bytes).is_ok());
                fs::write(&path, &bytes).unwrap();
            }
        }
        assert!(read_edited_image(&path, 1).is_none());
        let link = directory.path().join("link.png");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        assert!(read_edited_image(&link, MAX_THUMBNAIL_BYTES).is_none());
        fs::write(&path, b"\x89PNG\r\n\x1a\n").unwrap();
        assert!(read_edited_image(&path, MAX_THUMBNAIL_BYTES).is_none());
    }
    #[test]
    fn thumbnail_cache_pruning_is_bounded_and_name_scoped() {
        let directory = tempfile::tempdir().unwrap();
        let unrelated = directory.path().join("private.png");
        fs::write(&unrelated, b"private").unwrap();
        for _ in 0..270 {
            fs::write(
                directory
                    .path()
                    .join(format!("entry-{}-1-64.png", uuid::Uuid::new_v4())),
                b"thumbnail",
            )
            .unwrap();
        }
        prune_thumbnail_cache(directory.path());
        assert_eq!(fs::read_dir(directory.path()).unwrap().count(), 256);
        assert_eq!(fs::read(unrelated).unwrap(), b"private");
    }

    #[test]
    fn semantic_file_images_and_mime_authority() {
        for (mime, bytes, kind) in [
            ("image/png", &b"https://example.test"[..], EntryKind::Image),
            ("application/octet-stream", b"hello", EntryKind::Binary),
            ("text/plain", b"https://example.test", EntryKind::Link),
            ("text/plain", br#"{"ok":true}"#, EntryKind::Json),
            ("text/plain", b"#1a2b3c", EntryKind::Color),
            ("", b"ordinary text", EntryKind::Text),
            ("", &[0xff, 0xfe], EntryKind::Binary),
        ] {
            assert_eq!(ResolvedContent::resolve(mime, bytes, 1024).kind(), kind);
        }
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("screen shot.png");
        image::RgbaImage::new(7, 5).save(&path).unwrap();
        let uri = Url::from_file_path(&path).unwrap().to_string();
        for mime in ["text/plain", "text/uri-list", "text/x-uri"] {
            let content = ResolvedContent::resolve(mime, uri.as_bytes(), 1024 * 1024);
            assert_eq!(content.kind(), EntryKind::Image);
            assert_eq!(content.local_image().unwrap().path, path);
        }
        let content = ResolvedContent::resolve(
            "x-special/gnome-copied-files",
            format!("cut\n{uri}\n{uri}\n").as_bytes(),
            1024 * 1024,
        );
        assert!(content.local_image().is_none());
        let files = content.into_files();
        assert_eq!(files.len(), 2);
        assert_eq!(files[0].operation, FileSelectionOperation::Cut);
        let link = directory.path().join("link.png");
        std::os::unix::fs::symlink(&path, &link).unwrap();
        let link = Url::from_file_path(link).unwrap();
        assert!(
            ResolvedContent::resolve("text/uri-list", link.as_str().as_bytes(), 1024 * 1024)
                .local_image()
                .is_none()
        );
    }

    #[test]
    fn plain_text_only_yields_file_uris() {
        for text in [
            "TODO: buy milk",
            "https://example.test/a.png",
            "mailto:a@b.test",
        ] {
            let content = ResolvedContent::resolve("text/plain", text.as_bytes(), 1024);
            assert!(content.into_files().is_empty(), "{text}");
        }
        let files =
            ResolvedContent::resolve("text/plain", b"note\nfile:///tmp/a.txt\n", 1024).into_files();
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].uri.reveal_secret(), "file:///tmp/a.txt");
        // URI lists may legitimately name remote resources.
        let files =
            ResolvedContent::resolve("text/uri-list", b"https://example.test/a", 1024).into_files();
        assert_eq!(files.len(), 1);
    }

    fn stored(mime: &str, bytes: &[u8]) -> StoredEntry {
        StoredEntry {
            summary: crate::model::EntrySummary {
                id: "entry".into(),
                revision: 1,
                kind: EntryKind::Text,
                mime: mime.into(),
                byte_size: bytes.len() as u64,
                favorite: false,
                current: false,
                preview: String::new(),
            },
            mime: mime.into(),
            bytes: Secret::new(bytes.to_vec().into()),
        }
    }

    /// An address is made longer than what was copied, and the name of a file is in the answer
    /// beside it.
    #[test]
    fn the_answer_fits_whatever_addresses_a_text_has() {
        let most = |start: &str, rest: &str, lines: usize| {
            let room = (MAX_DETAILS_BYTES / lines - start.len() - 1) / rest.len();
            format!("{start}{}\n", rest.repeat(room)).repeat(lines)
        };
        for lines in [1, 2, MAX_FILES] {
            for (start, rest) in [
                ("file:///", "{"),
                ("file:", "{"),
                ("file:///", "%ff"),
                ("file:///", "é"),
                ("a:/", "{"),
                // The longest: the last part of the address is the name.
                ("http://a/", "`"),
                ("http://", "é."),
                // One letter for six.
                ("http://", "㌖."),
            ] {
                let text = most(start, rest, lines);
                let details = entry_details(stored("text/uri-list", text.as_bytes()), usize::MAX);
                let told = details;
                assert_eq!(told.files.len(), lines, "{start}{rest}");
                let written = clip_api::clipboard::Details::write_answer(&Ok(told));
                assert!(written.is_ok(), "{start}{rest}, {lines} lines");
            }
        }
    }

    #[test]
    fn truncated_details_keep_the_valid_utf8_prefix() {
        // "日本語" is three 3-byte characters; a 7-byte cut splits the third.
        let details = entry_details(stored("text/plain", "日本語".as_bytes()), 7);
        assert!(details.preview_truncated);
        assert_eq!(details.text.unwrap().reveal_secret(), "日本");
        let details = entry_details(stored("text/plain", "日本語".as_bytes()), 9);
        assert!(!details.preview_truncated);
        assert_eq!(details.text.unwrap().reveal_secret(), "日本語");
        // Genuinely invalid bytes inside the window still have no text.
        let details = entry_details(stored("text/plain", &[b'a', 0xff, b'b', b'c']), 3);
        assert!(details.text.is_none());
    }
}

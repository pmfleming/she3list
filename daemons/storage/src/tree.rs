use crate::{
    caches::{owned, uid},
    model::{links_allowed, manifests_refused, stamp, stamp_ns},
};
use anyhow::{Result, ensure};
use std::{
    collections::HashSet,
    fs::{self, Metadata},
    os::unix::{ffi::OsStrExt, fs::MetadataExt},
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    time::Instant,
};

const MAX_FILES: usize = 2_000_000;
// FNV-1a/64 over an explicit byte encoding; never Rust's version-dependent
// Hash implementations. This is a change detector, not an authenticity proof.
struct Fingerprint(u64);
impl Fingerprint {
    fn new() -> Self {
        Self(0xcbf29ce484222325)
    }
    fn bytes(&mut self, bytes: &[u8]) {
        for byte in bytes {
            self.0 = (self.0 ^ u64::from(*byte)).wrapping_mul(0x100000001b3);
        }
    }
    // Signed timestamps are encoded as their two's-complement u64 bytes.
    fn entry(&mut self, path: &Path, meta: &Metadata) {
        let bytes = path.as_os_str().as_bytes();
        self.bytes(&(bytes.len() as u64).to_le_bytes());
        self.bytes(bytes);
        self.bytes(&[u8::from(meta.is_dir())]);
        for value in [
            meta.dev().to_le_bytes(),
            meta.ino().to_le_bytes(),
            meta.len().to_le_bytes(),
            meta.mtime().to_le_bytes(),
            meta.mtime_nsec().to_le_bytes(),
            meta.ctime().to_le_bytes(),
            meta.ctime_nsec().to_le_bytes(),
        ] {
            self.bytes(&value);
        }
    }
}
#[derive(Debug, Default)]
pub(crate) struct Tree {
    pub files: Vec<(PathBuf, Metadata)>,
    pub dirs: Vec<(PathBuf, Metadata)>,
    pub fingerprint: u64,
    // Last use: the newest mtime/ctime of any entry, or atime of a regular
    // file. Reads move atime (relatime: about daily; noatime: never) without
    // changing ctime, so atime stays out of the fingerprint and out of the
    // per-file identity rechecked before each unlink. Directory atimes are
    // ignored: inventory itself lists directories, which would refresh them.
    // The only file this daemon reads inside a candidate is a log batch's
    // .storage-completed.json, so its atime is ignored too.
    pub newest: u64,
    // The newest mtime/ctime in nanoseconds: the last write, never a read.
    pub written: u64,
    pub bytes: u64,
}
impl Tree {
    // One measured entry: its last use (`used` is a counted atime, else 0),
    // its last write and its identity.
    fn observe(&mut self, digest: &mut Fingerprint, path: &Path, meta: &Metadata, used: i64) {
        self.newest = self
            .newest
            .max(stamp(meta.mtime().max(meta.ctime()).max(used)));
        self.written = self.written.max(
            stamp_ns(meta.mtime(), meta.mtime_nsec())
                .max(stamp_ns(meta.ctime(), meta.ctime_nsec())),
        );
        digest.entry(path, meta);
    }
}
// Names a candidate of this kind may not contain.
fn admissible(name: &str, manifests_refused: bool) -> bool {
    name != ".git"
        && !(manifests_refused
            && matches!(
                name,
                "Cargo.toml" | "package.json" | "CMakeLists.txt" | "pyproject.toml"
            ))
}
pub(crate) fn tree(
    path: &Path,
    kind: &str,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Tree> {
    ensure!(
        path.is_absolute() && fs::canonicalize(path)? == path && owned(path),
        "Unsafe artifact path"
    );
    let (manifests, links) = (manifests_refused(kind), links_allowed(kind));
    let device = fs::symlink_metadata(path)?.dev();
    let mut result = Tree::default();
    let mut todo = vec![path.to_owned()];
    let mut seen = HashSet::new();
    let mut digest = Fingerprint::new();
    while let Some(directory) = todo.pop() {
        ensure!(
            !cancel.load(Ordering::Relaxed) && Instant::now() < deadline,
            "Scan interrupted"
        );
        let dm = fs::symlink_metadata(&directory)?;
        ensure!(
            dm.is_dir() && !dm.file_type().is_symlink() && dm.dev() == device && owned(&directory),
            "Unsafe artifact directory"
        );
        result.observe(&mut digest, &directory, &dm, 0);
        result.dirs.push((directory.clone(), dm));
        let mut entries: Vec<_> = fs::read_dir(&directory)?.collect::<std::io::Result<_>>()?;
        entries.sort_by_key(|e| e.file_name());
        for entry in entries {
            ensure!(
                result.files.len() + result.dirs.len() < MAX_FILES,
                "Artifact entry limit exceeded"
            );
            let name = entry.file_name();
            ensure!(
                admissible(&name.to_string_lossy(), manifests),
                "Source or nested repository in artifact"
            );
            let path = entry.path();
            let meta = fs::symlink_metadata(&path)?;
            let symlink = meta.file_type().is_symlink();
            ensure!(
                (!symlink || links) && meta.dev() == device && meta.uid() == uid(),
                "Foreign, mounted or symlinked artifact"
            );
            if meta.is_dir() {
                todo.push(path);
                continue;
            }
            ensure!(
                meta.is_file() || (links && symlink),
                "Special file in artifact"
            );
            let counted = meta.is_file() && name != ".storage-completed.json";
            result.observe(
                &mut digest,
                &path,
                &meta,
                if counted { meta.atime() } else { 0 },
            );
            if seen.insert((meta.dev(), meta.ino())) {
                result.bytes += meta.blocks() * 512;
            }
            result.files.push((path, meta));
        }
    }
    result.fingerprint = digest.0;
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::Fingerprint;
    #[test]
    fn fnv1a_vectors_stay_fixed_across_toolchains() {
        let mut digest = Fingerprint::new();
        assert_eq!(digest.0, 0xcbf29ce484222325);
        digest.bytes(b"hello");
        assert_eq!(digest.0, 0xa430d84680aabd0b);
        let mut split = Fingerprint::new();
        split.bytes(b"he");
        split.bytes(b"llo");
        assert_eq!(split.0, digest.0);
    }
}

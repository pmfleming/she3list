use crate::{
    caches::{COMPLETED, owned, uid},
    model::{Kind, links_allowed, manifests_refused, stamp},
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
        self.place(path, meta);
        self.written(meta, (meta.ctime(), meta.ctime_nsec()));
    }
    fn place(&mut self, path: &Path, meta: &Metadata) {
        let bytes = path.as_os_str().as_bytes();
        self.bytes(&(bytes.len() as u64).to_le_bytes());
        self.bytes(bytes);
        self.bytes(&[u8::from(meta.is_dir())]);
        for value in [meta.dev(), meta.ino()] {
            self.bytes(&value.to_le_bytes());
        }
    }
    fn written(&mut self, meta: &Metadata, (ctime, ctime_nsec): (i64, i64)) {
        self.bytes(&meta.len().to_le_bytes());
        for value in [meta.mtime(), meta.mtime_nsec(), ctime, ctime_nsec] {
            self.bytes(&value.to_le_bytes());
        }
    }
}
// What one traversal establishes about a tree, whether or not its entries are
// kept.
#[derive(Debug, Default)]
pub(crate) struct Summary {
    pub fingerprint: u64,
    // Last use: the newest mtime/ctime of any entry, or atime of a regular
    // file. Reads move atime (relatime: about daily; noatime: never) without
    // changing ctime, so atime stays out of the fingerprint and out of the
    // per-file identity rechecked before each unlink. Directory atimes are
    // ignored: inventory itself lists directories, which would refresh them.
    // The only file this daemon reads inside a candidate is a log batch's
    // .storage-completed, so its atime is ignored too.
    pub newest: u64,

    // Allocated blocks of every directory and file. A file with other hard
    // links counts only where the caller sees its inode first.
    pub bytes: u64,
}
impl Summary {
    // One measured entry: its last use and its identity.
    fn observe(&mut self, digest: &mut Fingerprint, path: &Path, meta: &Metadata) {
        let used = read_at(path, meta);
        self.newest = self
            .newest
            .max(stamp(meta.mtime().max(meta.ctime()).max(used)));

        digest.entry(path, meta);
    }
}
// The atime that counts as a use: a regular file's, never a directory's (see
// `newest`) nor a log batch's completion marker, which this daemon reads.
fn read_at(path: &Path, meta: &Metadata) -> i64 {
    let marker = path.file_name().is_some_and(|n| n == COMPLETED);
    if meta.is_file() && !marker {
        meta.atime()
    } else {
        0
    }
}
// A subtree's summary, built from the entries a larger traversal visits. The
// traversal visits a subtree contiguously and in the order it would visit it
// alone, so this is what measuring the subtree alone finds, except `bytes`:
// directories and files without other hard links, the blocks that removing
// the subtree actually frees.
pub(crate) struct Digest {
    summary: Summary,
    digest: Fingerprint,
}
impl Digest {
    pub(crate) fn new() -> Self {
        Self {
            summary: Summary::default(),
            digest: Fingerprint::new(),
        }
    }
    pub(crate) fn entry(&mut self, path: &Path, meta: &Metadata) {
        self.summary.observe(&mut self.digest, path, meta);
        if meta.is_dir() || meta.nlink() <= 1 {
            self.summary.bytes += meta.blocks() * 512;
        }
    }
    pub(crate) fn finish(self) -> Summary {
        Summary {
            fingerprint: self.digest.0,
            ..self.summary
        }
    }
}
// A measured tree with every entry kept, for cleanup to revalidate and remove.
#[derive(Debug, Default)]
pub(crate) struct Tree {
    pub files: Vec<(PathBuf, Metadata)>,
    pub dirs: Vec<(PathBuf, Metadata)>,
    pub summary: Summary,
}
impl Tree {
    // The identity of every entry that is not `gone`, in one number: a tree that
    // was partly removed has it again when it is measured anew, unless anything was
    // added to it, changed or taken away meanwhile. Removing an entry changes the
    // times of its directory and, where it had other names, the ctime of the file:
    // directories count without their times, and `ctime` tells that of a file.
    pub(crate) fn left(
        &self,
        gone: &dyn Fn(&Path) -> bool,
        ctime: &dyn Fn(&Metadata) -> (i64, i64),
    ) -> u64 {
        let mut digest = Fingerprint::new();
        for (path, meta) in self.files.iter().chain(&self.dirs) {
            if gone(path) {
                continue;
            }
            digest.place(path, meta);
            if !meta.is_dir() {
                digest.written(meta, ctime(meta));
            }
        }
        digest.0
    }
}
// Names a candidate of this kind may not contain. Agent scratch is not under
// a workspace: what a session left there, nested repositories and source
// manifests included, is its own, and is unlinked without being followed.
fn admissible(name: &str, kind: Kind) -> bool {
    kind == Kind::AgentScratch
        || (name != ".git"
            && !(manifests_refused(kind)
                && matches!(
                    name,
                    "Cargo.toml" | "package.json" | "CMakeLists.txt" | "pyproject.toml"
                )))
}
// Sockets and FIFOs an agent session left behind. Unlinking one never opens it.
fn special_allowed(kind: Kind, meta: &Metadata) -> bool {
    use std::os::unix::fs::FileTypeExt;
    let file_type = meta.file_type();
    kind == Kind::AgentScratch && (file_type.is_socket() || file_type.is_fifo())
}
// For cleanup: the tree with every entry, hard links counted once.
pub(crate) fn tree(
    path: &Path,
    kind: Kind,
    cancel: &AtomicBool,
    deadline: Instant,
) -> Result<Tree> {
    let mut seen = HashSet::new();
    let (mut files, mut dirs) = (vec![], vec![]);
    let summary = traverse(
        path,
        kind,
        (cancel, deadline),
        &mut |meta| seen.insert((meta.dev(), meta.ino())),
        &mut |path, meta| match meta.is_dir() {
            true => dirs.push((path, meta)),
            false => files.push((path, meta)),
        },
    )?;
    Ok(Tree {
        files,
        dirs,
        summary,
    })
}
// For inventory: the same traversal, keeping nothing per entry, showing
// `visit` every entry once checked, in traversal order. `first` decides
// whether a file with other hard links is counted here.
pub(crate) fn measure_visiting(
    path: &Path,
    kind: Kind,
    (cancel, deadline): (&AtomicBool, Instant),
    first: &mut dyn FnMut(&Metadata) -> bool,
    visit: &mut dyn FnMut(&Path, &Metadata),
) -> Result<Summary> {
    let mut visit = |path: PathBuf, meta: Metadata| visit(&path, &meta);
    traverse(path, kind, (cancel, deadline), first, &mut visit)
}
// The one sorted, validated traversal behind tree() and measure(), so a scan's
// fingerprint is the one cleanup measures again. `visit` receives each entry
// once checked, every directory before its contents and files grouped by
// parent.
fn traverse(
    path: &Path,
    kind: Kind,
    (cancel, deadline): (&AtomicBool, Instant),
    first: &mut dyn FnMut(&Metadata) -> bool,
    visit: &mut dyn FnMut(PathBuf, Metadata),
) -> Result<Summary> {
    ensure!(
        path.is_absolute() && fs::canonicalize(path)? == path && owned(path),
        "Unsafe artifact path"
    );
    let mut walk = Traversal {
        kind,
        links: links_allowed(kind),
        device: fs::symlink_metadata(path)?.dev(),
        result: Summary::default(),
        digest: Fingerprint::new(),
    };
    let mut todo = vec![path.to_owned()];
    let mut entries = 0;
    while let Some(directory) = todo.pop() {
        ensure!(
            !cancel.load(Ordering::Relaxed) && Instant::now() < deadline,
            "Scan interrupted"
        );
        let (dm, children) = walk.directory(&directory)?;
        visit(directory, dm);
        entries += 1;
        for entry in children {
            ensure!(entries < MAX_FILES, "Artifact entry limit exceeded");
            let (path, meta) = walk.child(&entry)?;
            if meta.is_dir() {
                todo.push(path);
                continue;
            }
            walk.file(&path, &meta, first)?;
            visit(path, meta);
            entries += 1;
        }
    }
    walk.result.fingerprint = walk.digest.0;
    Ok(walk.result)
}
// One traversal's checks and running totals. Every entry is observed in the
// order it is met, which is what makes the fingerprint.
struct Traversal {
    kind: Kind,
    links: bool,
    device: u64,
    result: Summary,
    digest: Fingerprint,
}
impl Traversal {
    // A directory once checked and counted, with its children in name order.
    fn directory(&mut self, directory: &Path) -> Result<(Metadata, Vec<fs::DirEntry>)> {
        let dm = fs::symlink_metadata(directory)?;
        ensure!(
            dm.is_dir()
                && !dm.file_type().is_symlink()
                && dm.dev() == self.device
                && owned(directory),
            "Unsafe artifact directory"
        );
        self.result.observe(&mut self.digest, directory, &dm);
        self.result.bytes += dm.blocks() * 512;
        let mut children: Vec<_> = fs::read_dir(directory)?.collect::<std::io::Result<_>>()?;
        children.sort_by_key(fs::DirEntry::file_name);
        Ok((dm, children))
    }
    // A directory's entry that may be in this kind of artifact: this user's,
    // on the artifact's device, and a symlink only where the kind has them.
    fn child(&self, entry: &fs::DirEntry) -> Result<(PathBuf, Metadata)> {
        let name = entry.file_name();
        ensure!(
            admissible(&name.to_string_lossy(), self.kind),
            "Source or nested repository in artifact"
        );
        let path = entry.path();
        let meta = fs::symlink_metadata(&path)?;
        ensure!(
            (!meta.file_type().is_symlink() || self.links)
                && meta.dev() == self.device
                && meta.uid() == uid(),
            "Foreign, mounted or symlinked artifact"
        );
        Ok((path, meta))
    }
    // A checked entry that is not a directory, observed and counted. `first`
    // decides whether a file with other hard links is counted here.
    fn file(
        &mut self,
        path: &Path,
        meta: &Metadata,
        first: &mut dyn FnMut(&Metadata) -> bool,
    ) -> Result<()> {
        let symlink = meta.file_type().is_symlink();
        ensure!(
            meta.is_file() || (self.links && symlink) || special_allowed(self.kind, meta),
            "Special file in artifact"
        );
        self.result.observe(&mut self.digest, path, meta);
        if meta.nlink() <= 1 || first(meta) {
            self.result.bytes += meta.blocks() * 512;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::Fingerprint;
    #[test]
    fn inventory_and_cleanup_traversals_measure_a_tree_identically() {
        use super::{HashSet, Kind, Metadata, MetadataExt, Summary, fs, measure_visiting, tree};
        use std::{
            sync::atomic::AtomicBool,
            time::{Duration, Instant},
        };
        let measure = |root: &std::path::Path,
                       kind: Kind,
                       cancel: &AtomicBool,
                       deadline: Instant,
                       first: &mut dyn FnMut(&Metadata) -> bool|
         -> anyhow::Result<Summary> {
            measure_visiting(root, kind, (cancel, deadline), first, &mut |_, _| {})
        };
        let temporary = tempfile::tempdir().unwrap();
        let root = temporary
            .path()
            .canonicalize()
            .unwrap()
            .join("node_modules");
        fs::create_dir_all(root.join("a/b")).unwrap();
        fs::create_dir_all(root.join("c")).unwrap();
        for (name, size) in [("a/one", 100), ("a/b/two", 9000), ("c/three", 5000)] {
            fs::write(root.join(name), vec![7u8; size]).unwrap();
        }
        fs::hard_link(root.join("a/b/two"), root.join("c/alias")).unwrap();
        std::os::unix::fs::symlink("../a/one", root.join("c/link")).unwrap();
        let (cancel, deadline) = (
            AtomicBool::new(false),
            Instant::now() + Duration::from_secs(10),
        );
        let full = tree(&root, Kind::NodeModules, &cancel, deadline).unwrap();
        let mut seen = HashSet::new();
        let mut first = |m: &fs::Metadata| seen.insert((m.dev(), m.ino()));
        let streamed = measure(&root, Kind::NodeModules, &cancel, deadline, &mut first).unwrap();
        let summary = |s: &super::Summary| (s.fingerprint, s.newest, s.bytes);
        assert_eq!(summary(&full.summary), summary(&streamed));
        assert_eq!((full.files.len(), full.dirs.len()), (5, 4));
        let blocks = |entries: &[(std::path::PathBuf, fs::Metadata)]| -> u64 {
            entries.iter().map(|(_, m)| m.blocks() * 512).sum()
        };
        let linked = fs::metadata(root.join("c/alias")).unwrap().blocks() * 512;
        assert_eq!(
            streamed.bytes,
            blocks(&full.files) + blocks(&full.dirs) - linked
        );
        // A hard link counted elsewhere first is not counted again here.
        let elsewhere =
            measure(&root, Kind::NodeModules, &cancel, deadline, &mut |_| false).unwrap();
        assert_eq!(elsewhere.fingerprint, streamed.fingerprint);
        assert_eq!(streamed.bytes - elsewhere.bytes, linked);
    }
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

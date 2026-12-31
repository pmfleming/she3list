// Read-only advice about storage this daemon measures but never deletes.
// Each advisory is one row the panel shows with one figure. Every scan
// computes them and saves them with its snapshot, so that reading state
// never looks at the disk.
use crate::model::Config;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

// Nix GC roots by where they live.
pub const NIX_GC_ROOTS: &str = "nix-gc-roots";
// One advisory: what it is about (`kind`), which part of it (`subject`,
// machine-readable), how many, and optionally how large and its largest
// parts, most first. `partial` when not everything could be read.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Advisory {
    pub kind: String,
    pub subject: String,
    pub count: u64,
    #[serde(default)]
    pub bytes: Option<u64>,
    #[serde(default)]
    pub details: Vec<Detail>,
    #[serde(default)]
    pub partial: bool,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Detail {
    pub subject: String,
    pub count: u64,
    #[serde(default)]
    pub bytes: Option<u64>,
}
// Where Nix records the roots builds leave behind (`result` links,
// `--out-link`, `--add-root`): one symlink each, to the root's location, and
// where the system keeps temporary files.
#[derive(Clone, Copy)]
pub(crate) struct Places<'a> {
    pub(crate) auto: &'a Path,
    pub(crate) tmp: &'a Path,
}
pub(crate) fn system() -> Places<'static> {
    Places {
        auto: Path::new("/nix/var/nix/gcroots/auto"),
        tmp: Path::new("/tmp"),
    }
}
// Every advisory a scan reports.
pub(crate) fn advisories(places: Places, config: &Config) -> Vec<Advisory> {
    gc_roots(places, config, MAX_ROOTS)
}

// Roots read at most; the rest is left out and the advisories are partial.
const MAX_ROOTS: usize = 100_000;
// Largest parts listed per advisory.
const MAX_DETAILS: usize = 8;
// Where a root lives, in the order the panel lists them.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Group {
    // Under a configured workspace root, by the project directly beneath it.
    Workspace,
    // Under the system's temporary directory.
    Tmp,
    // Elsewhere in home.
    Home,
    Elsewhere,
    // The location no longer exists: Nix drops the root at its next GC.
    Dangling,
    // The link or its location could not be read.
    Unreadable,
}
impl Group {
    fn name(self) -> &'static str {
        match self {
            Self::Workspace => "workspace",
            Self::Tmp => "tmp",
            Self::Home => "home",
            Self::Elsewhere => "elsewhere",
            Self::Dangling => "dangling",
            Self::Unreadable => "unreadable",
        }
    }
}
// Counts per group, and per directory within it. Only the symlinks in the
// auto directory and their locations are read: never the store, never a
// closure.
fn gc_roots(places: Places, config: &Config, limit: usize) -> Vec<Advisory> {
    let Ok(entries) = fs::read_dir(places.auto) else {
        return vec![];
    };
    let mut groups = BTreeMap::<Group, BTreeMap<PathBuf, u64>>::new();
    let (mut partial, mut counted) = (false, 0);
    for entry in entries {
        if counted >= limit {
            partial = true;
            break;
        }
        let (group, under) = match entry.map(|entry| root(places, config, &entry)) {
            Ok(Some(placed)) => placed,
            Ok(None) => continue,
            Err(_) => (Group::Unreadable, places.auto.into()),
        };
        counted += 1;
        *groups.entry(group).or_default().entry(under).or_default() += 1;
    }
    let advisory = |(group, parts): (Group, BTreeMap<PathBuf, u64>)| {
        let mut details: Vec<_> = parts.into_iter().collect();
        details.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        Advisory {
            kind: NIX_GC_ROOTS.into(),
            subject: group.name().into(),
            count: details.iter().map(|(_, count)| count).sum(),
            bytes: None,
            details: (details.into_iter().take(MAX_DETAILS))
                .map(|(path, count)| Detail {
                    subject: path.display().to_string(),
                    count,
                    bytes: None,
                })
                .collect(),
            partial,
        }
    };
    groups.into_iter().map(advisory).collect()
}
// One entry's group and the directory it counts under; None for anything
// but a symlink, which Nix never puts there.
fn root(places: Places, config: &Config, entry: &fs::DirEntry) -> Option<(Group, PathBuf)> {
    let unreadable = (Group::Unreadable, places.auto.into());
    let Ok(kind) = entry.file_type() else {
        return Some(unreadable);
    };
    if !kind.is_symlink() {
        return None;
    }
    let Ok(target) = fs::read_link(entry.path()) else {
        return Some(unreadable);
    };
    let location = places.auto.join(target);
    let (group, under) = place(places, config, &location);
    match fs::symlink_metadata(&location) {
        Ok(_) => Some((group, under)),
        Err(error) if matches!(error.kind(), ErrorKind::NotFound | ErrorKind::NotADirectory) => {
            Some((Group::Dangling, under))
        }
        Err(_) => Some((Group::Unreadable, under)),
    }
}
// Where a location lies, and the directory it counts under: the project
// directly beneath a workspace root (the innermost root holding it), else
// the first directory beneath the temporary directory, home or `/`.
fn place(places: Places, config: &Config, location: &Path) -> (Group, PathBuf) {
    let roots = config.workspace_roots.iter();
    let inside = |base: &&PathBuf| location.starts_with(base) && location != *base;
    if let Some(root) = roots.filter(inside).max_by_key(|r| r.components().count()) {
        return (Group::Workspace, beneath(root, location));
    }
    for (group, base) in [(Group::Tmp, places.tmp), (Group::Home, &config.home)] {
        if location.starts_with(base) {
            return (group, beneath(base, location));
        }
    }
    (Group::Elsewhere, beneath(Path::new("/"), location))
}
// `base` and the first component of `location` below it.
fn beneath(base: &Path, location: &Path) -> PathBuf {
    let first = location
        .strip_prefix(base)
        .ok()
        .and_then(|rest| rest.components().next());
    first.map_or_else(|| base.into(), |name| base.join(name))
}

#[cfg(test)]
mod tests {
    use super::{Advisory, Config, Detail, Places, fs, gc_roots};
    use std::{
        os::unix::fs::symlink,
        path::{Path, PathBuf},
    };
    fn config(home: &Path) -> Config {
        Config {
            home: home.into(),
            workspace_roots: vec![home.join("Projects")],
            observation_roots: vec![],
            agent_scratch: None,
            state_directory: None,
            policy: Default::default(),
        }
    }
    // A location that exists: a root's own `result` symlink into the store.
    fn present(path: &Path) {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        symlink("/nix/store/0000-missing", path).unwrap();
    }
    fn row(advisories: &[Advisory], subject: &str) -> (u64, Vec<(String, u64)>) {
        let found = advisories.iter().find(|a| a.subject == subject);
        let found = found.unwrap_or_else(|| panic!("{subject}: {advisories:?}"));
        let details = found
            .details
            .iter()
            .map(|d: &Detail| (d.subject.clone(), d.count));
        (found.count, details.collect())
    }
    // Roots in a workspace, under tmp, elsewhere in home and outside it, two
    // dangling ones, and one whose directory can be made unsearchable.
    struct Roots {
        _temporary: tempfile::TempDir,
        base: PathBuf,
        home: PathBuf,
        tmp: PathBuf,
        auto: PathBuf,
        big: PathBuf,
        locked: PathBuf,
    }
    fn roots() -> Roots {
        let temporary = tempfile::tempdir().unwrap();
        let base = temporary.path().canonicalize().unwrap();
        let (home, tmp, auto) = (base.join("home"), base.join("tmp"), base.join("auto"));
        fs::create_dir_all(&auto).unwrap();
        let projects = home.join("Projects");
        let big = projects.join("big");
        let mut links = vec![];
        for location in [
            big.join("result"),
            big.join("sub/gc-roots/x"),
            projects.join("small/result"),
            tmp.join("run1/gc-roots/x"),
            home.join(".cache/x/result"),
            base.join("other/result"),
        ] {
            present(&location);
            links.push(location);
        }
        // Gone, and a location below a file: both dangling.
        links.push(tmp.join("run1/gc-roots/gone"));
        fs::write(big.join("file"), "").unwrap();
        links.push(big.join("file/result"));
        // A location whose directory cannot be searched.
        let locked = home.join("locked");
        present(&locked.join("result"));
        links.push(locked.join("result"));
        for (i, location) in links.iter().enumerate() {
            symlink(location, auto.join(format!("{i:02}"))).unwrap();
        }
        // Not a root: Nix only puts symlinks there.
        fs::write(auto.join("stray"), "").unwrap();
        fs::create_dir(auto.join("directory")).unwrap();
        Roots {
            _temporary: temporary,
            base,
            home,
            tmp,
            auto,
            big,
            locked,
        }
    }
    fn searchable(path: &Path, yes: bool) {
        use std::os::unix::fs::PermissionsExt;
        let mode = if yes { 0o700 } else { 0o000 };
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }
    fn shown(path: &Path) -> String {
        path.display().to_string()
    }
    #[test]
    fn gc_roots_are_grouped_by_where_they_live_without_following_them() {
        let r = roots();
        let places = Places {
            auto: &r.auto,
            tmp: &r.tmp,
        };
        searchable(&r.locked, false);
        let advisories = gc_roots(places, &config(&r.home), 1000);
        searchable(&r.locked, true);
        let subjects: Vec<_> = advisories.iter().map(|a| a.subject.as_str()).collect();
        let root = rustix::process::getuid().is_root();
        let mut expected = vec!["workspace", "tmp", "home", "elsewhere", "dangling"];
        if !root {
            expected.push("unreadable");
        }
        assert_eq!(subjects, expected);
        let small = r.home.join("Projects/small");
        assert_eq!(
            row(&advisories, "workspace"),
            (3, vec![(shown(&r.big), 2), (shown(&small), 1)])
        );
        let run = shown(&r.tmp.join("run1"));
        assert_eq!(row(&advisories, "tmp"), (1, vec![(run.clone(), 1)]));
        let cache = (shown(&r.home.join(".cache")), 1);
        let locked_home = (shown(&r.locked), 1);
        let home_rows = if root {
            (2, vec![cache.clone(), locked_home.clone()])
        } else {
            (1, vec![cache])
        };
        assert_eq!(row(&advisories, "home"), home_rows);
        let top = r.base.components().nth(1).unwrap();
        let top = shown(&Path::new("/").join(top));
        assert_eq!(row(&advisories, "elsewhere"), (1, vec![(top, 1)]));
        assert_eq!(
            row(&advisories, "dangling"),
            (2, vec![(shown(&r.big), 1), (run, 1)])
        );
        if !root {
            assert_eq!(row(&advisories, "unreadable"), (1, vec![locked_home]));
        }
        assert!(advisories.iter().all(|a| a.kind == "nix-gc-roots"));
        assert!(advisories.iter().all(|a| !a.partial && a.bytes.is_none()));
    }
    #[test]
    fn gc_roots_stop_at_their_limit_and_need_a_readable_auto_directory() {
        let r = roots();
        let places = Places {
            auto: &r.auto,
            tmp: &r.tmp,
        };
        // Bounded: beyond the limit nothing more is read, and they say so.
        let bounded = gc_roots(places, &config(&r.home), 4);
        assert_eq!(bounded.iter().map(|a| a.count).sum::<u64>(), 4);
        assert!(bounded.iter().all(|a| a.partial));
        // No auto directory, or one that cannot be read: no advice.
        let missing = Places {
            auto: &r.base.join("none"),
            tmp: &r.tmp,
        };
        assert!(gc_roots(missing, &config(&r.home), 1000).is_empty());
        if !rustix::process::getuid().is_root() {
            searchable(&r.auto, false);
            assert!(gc_roots(places, &config(&r.home), 1000).is_empty());
            searchable(&r.auto, true);
        }
    }
}

use std::{
    fs, io,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use shelllist_daemon_core::socket::fingerprint;

/// A folder that goes when the test ends.
struct Folder(PathBuf);

impl Folder {
    fn new(files: &[(&str, &str)]) -> Self {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let name = format!("socket-{}", NEXT.fetch_add(1, Ordering::Relaxed));
        let folder = Self(Path::new(env!("CARGO_TARGET_TMPDIR")).join(name));
        let _ = fs::remove_dir_all(&folder.0);
        fs::create_dir_all(&folder.0).unwrap();
        for (path, text) in files {
            folder.write(path, text);
        }
        folder
    }

    fn write(&self, path: &str, text: &str) {
        let path = self.0.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const FILES: [(&str, &str); 4] = [
    ("lib.rs", "pub mod deep;"),
    ("power.rs", "pub struct Power(u8);"),
    ("deep/mod.rs", "pub struct Deep;"),
    ("deep/er/mod.rs", ""),
];

#[test]
fn the_same_sources_have_the_same_fingerprint() {
    let first = Folder::new(&FILES);
    let mut backwards = FILES;
    backwards.reverse();
    let second = Folder::new(&backwards);
    assert_eq!(
        fingerprint(&[("x", &first.0)]).unwrap(),
        fingerprint(&[("x", &second.0)]).unwrap(),
        "neither the place nor the order of writing counts"
    );
}

#[test]
fn every_change_gives_another_one() {
    let folder = Folder::new(&FILES);
    let of = || fingerprint(&[("x", &folder.0)]).unwrap();
    let mut all = vec![of()];
    folder.write("power.rs", "pub struct Power(i8);"); // one byte
    all.push(of());
    folder.write("power.rs", "pub struct Power(u8);");
    assert_eq!(of(), all[0], "changed back");
    folder.write("deep/er/mod.rs", "//");
    all.push(of());
    folder.write("new.rs", "");
    all.push(of());
    fs::rename(folder.0.join("new.rs"), folder.0.join("other.rs")).unwrap();
    all.push(of());
    // The same bytes, with the border between name and content elsewhere.
    fs::remove_file(folder.0.join("other.rs")).unwrap();
    folder.write("ab", "c");
    all.push(of());
    fs::remove_file(folder.0.join("ab")).unwrap();
    folder.write("a", "bc");
    all.push(of());
    all.push(fingerprint(&[("y", &folder.0)]).unwrap());
    for (at, one) in all.iter().enumerate() {
        assert!(!all[..at].contains(one), "change {at} did not count");
    }
}

#[test]
fn the_crates_that_are_used_count_in_any_order() {
    let (one, two) = (Folder::new(&FILES), Folder::new(&[("lib.rs", "")]));
    let both = fingerprint(&[("one", &one.0), ("two", &two.0)]).unwrap();
    assert_eq!(
        both,
        fingerprint(&[("two", &two.0), ("one", &one.0)]).unwrap()
    );
    assert_ne!(
        both,
        fingerprint(&[("one", &two.0), ("two", &one.0)]).unwrap()
    );
    assert_ne!(both, fingerprint(&[("one", &one.0)]).unwrap());
    two.write("lib.rs", " ");
    assert_ne!(
        both,
        fingerprint(&[("one", &one.0), ("two", &two.0)]).unwrap()
    );
}

#[test]
fn a_wrong_folder_is_an_error() {
    let folder = Folder::new(&[]);
    let kind = |crates: &[(&str, &Path)]| fingerprint(crates).unwrap_err().kind();
    assert_eq!(kind(&[("x", &folder.0)]), io::ErrorKind::InvalidInput);
    let missing = folder.0.join("missing");
    assert_eq!(kind(&[("x", &missing)]), io::ErrorKind::NotFound);
    folder.write("lib.rs", "");
    let twice = [("x", folder.0.as_path()), ("x", &folder.0)];
    assert_eq!(kind(&twice), io::ErrorKind::InvalidInput);
    std::os::unix::fs::symlink("lib.rs", folder.0.join("link.rs")).unwrap();
    assert_eq!(kind(&[("x", &folder.0)]), io::ErrorKind::InvalidInput);
}

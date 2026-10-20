use std::{fs, os::unix::fs::PermissionsExt};
use update_worker::fs::{atomic_write, lock, private_directory};

#[test]
fn atomic_publication_preserves_targets_and_cleans_up_failed_writes() {
    let t = tempfile::tempdir().unwrap();
    let victim = t.path().join("victim");
    let state = t.path().join("state");
    fs::write(&victim, b"keep").unwrap();
    std::os::unix::fs::symlink(&victim, &state).unwrap();
    atomic_write(&state, b"new", 0o644).unwrap();
    assert_eq!(fs::read(&victim).unwrap(), b"keep");
    assert_eq!(fs::read(&state).unwrap(), b"new");
    assert_eq!(
        fs::metadata(&state).unwrap().permissions().mode() & 0o777,
        0o644
    );
    let blocked = t.path().join("blocked");
    fs::create_dir(&blocked).unwrap();
    fs::write(blocked.join("existing"), b"keep").unwrap();
    assert!(atomic_write(&blocked, b"lost", 0o644).is_err());
    assert_eq!(fs::read(blocked.join("existing")).unwrap(), b"keep");
    assert_eq!(fs::read_dir(t.path()).unwrap().count(), 3);
    atomic_write(&state, b"replacement", 0o644).unwrap();
    assert_eq!(fs::read(state).unwrap(), b"replacement");
}

#[test]
fn locks_are_exclusive_reusable_and_reject_untrusted_inodes() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("lock");
    let held = lock(&path, true).unwrap().unwrap();
    assert!(lock(&path, true).unwrap().is_none());
    drop(held);
    assert!(lock(&path, false).unwrap().is_some());
    fs::set_permissions(&path, fs::Permissions::from_mode(0o666)).unwrap();
    assert!(lock(&path, true).is_err());
    fs::remove_file(&path).unwrap();
    let target = t.path().join("target");
    fs::write(&target, "keep").unwrap();
    std::os::unix::fs::symlink(&target, &path).unwrap();
    assert!(lock(&path, true).is_err());
    assert_eq!(fs::read_to_string(target).unwrap(), "keep");
}

#[test]
fn state_directories_reject_symlinks_and_other_user_write_access() {
    let t = tempfile::tempdir().unwrap();
    let path = t.path().join("state");
    private_directory(&path).unwrap();
    for mode in [0o775, 0o777] {
        fs::set_permissions(&path, fs::Permissions::from_mode(mode)).unwrap();
        assert!(private_directory(&path).is_err());
    }
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    private_directory(&path).unwrap();
    let link = t.path().join("link");
    std::os::unix::fs::symlink(path, &link).unwrap();
    assert!(private_directory(&link).is_err());
}

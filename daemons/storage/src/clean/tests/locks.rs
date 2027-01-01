// Locks, tools and what a cleaned cache leaves behind.
use super::*;

#[test]
fn a_parent_is_looked_for_at_its_place_for_every_entry() {
    let temporary = tempfile::tempdir().unwrap();
    let parent = temporary.path().canonicalize().unwrap().join("parent");
    fs::create_dir(&parent).unwrap();
    let measured = [(parent.clone(), fs::metadata(&parent).unwrap())];
    let parents = Parents::new(&measured);
    let file = parent.join("file");
    fs::write(&file, "artifact").unwrap();
    let (fd, name) = parents.entry(&file).unwrap();
    assert!(rustix::fs::statat(&fd, name, AtFlags::SYMLINK_NOFOLLOW).is_ok());
    // Gone, another one in its place, and a link to where it is now.
    let saved = parent.with_file_name("saved");
    fs::rename(&parent, &saved).unwrap();
    assert!(parents.entry(&file).is_err());
    fs::create_dir(&parent).unwrap();
    assert!(parents.entry(&file).is_err());
    fs::remove_dir(&parent).unwrap();
    std::os::unix::fs::symlink(&saved, &parent).unwrap();
    assert!(parents.entry(&file).is_err());
    // Back at its place it is the measured one again.
    fs::remove_file(&parent).unwrap();
    fs::rename(&saved, &parent).unwrap();
    assert!(parents.entry(&file).is_ok());
    // Entries of a parent the tree never measured are refused.
    assert!(parents.entry(&parent.join("other/file")).is_err());
}

#[test]
fn shared_caches_recheck_tools_at_deletion_and_shutdown_after_tools_exit() {
    use std::os::unix::fs::PermissionsExt;
    for (suffix, kind, writer) in [
        (".npm/_cacache/content-v2/sha512/ab", Kind::Node, "npm"),
        (".npm/_npx/job", Kind::Node, "node"),
        (
            ".gradle/caches/9.0",
            Kind::Gradle,
            "java\0org.gradle.launcher.daemon.bootstrap.GradleDaemon",
        ),
        (".cache/pip/http-v2", Kind::Python, "python3\0-m\0pip"),
        (".cache/bun/pkg", Kind::Node, "bun"),
        (".cache/.bun/install/cache/pkg", Kind::Node, "bun"),
        (
            ".cache/ms-playwright/chromium-123",
            Kind::Playwright,
            "node",
        ),
        ("Projects/web/node_modules", Kind::NodeModules, "node"),
    ] {
        let (_temp, config, cache, proc) = shared_cache(suffix);
        if kind == Kind::NodeModules {
            for manifest in ["package.json", "package-lock.json"] {
                fs::write(cache.parent().unwrap().join(manifest), "{}").unwrap();
            }
        }
        let original = config.home.join("source.js");
        fs::write(&original, "source").unwrap();
        if matches!(kind, Kind::Node | Kind::NodeModules | Kind::Playwright) {
            std::os::unix::fs::symlink(&original, cache.join("external-link")).unwrap();
        }
        fs::write(cache.join("cache.lock"), "").unwrap();
        let manifest = cache.join("Cargo.lock");
        fs::write(&manifest, "immutable dependency manifest").unwrap();
        fs::set_permissions(&manifest, fs::Permissions::from_mode(0o444)).unwrap();
        let activity = |kind: Kind| caches::active_in(kind, &proc);
        let at = now() + 31 * DAY;
        let preview = measured(&config, at, &activity);
        assert_eq!(preview.candidates.len(), 1, "{suffix}");
        assert!(preview.candidates[0].eligible, "{suffix}: {preview:?}");
        fs::write(proc.join("123/cmdline"), writer).unwrap();
        let blocked = run(
            &config,
            &preview,
            Trigger::Manual,
            at,
            &activity,
            &until_deadline,
        );
        assert_eq!((blocked.removed, blocked.skipped), (0, 1), "{suffix}");
        let active_preview = measured(&config, at, &activity);
        assert!(active_preview.candidates[0].activity_blocked);
        assert!(!active_preview.candidates[0].eligible);
        fs::write(proc.join("123/cmdline"), "pipewire-pulse").unwrap();
        let run = run(
            &config,
            &active_preview,
            Trigger::Shutdown,
            at,
            &activity,
            &until_deadline,
        );
        assert!(run.removed >= 1, "{suffix}: {:?}", run.details);
        assert_eq!(run.skipped, 0, "{suffix}: {:?}", run.details);
        assert!(!cache.join("data").exists());
        assert!(cache.join("cache.lock").exists());
        assert_eq!(
            fs::read_to_string(manifest).unwrap(),
            "immutable dependency manifest"
        );
        assert_eq!(fs::read_to_string(original).unwrap(), "source");
    }
}

#[test]
fn native_shared_cache_locks_block_deletion_even_without_a_named_tool() {
    let (_temp, config, cache, proc) = shared_cache(".gradle/caches/9.0");
    let lock_path = cache.join("fileHashes.lock");
    fs::write(&lock_path, "").unwrap();
    let lock = File::open(&lock_path).unwrap();
    rustix::fs::flock(&lock, rustix::fs::FlockOperation::NonBlockingLockExclusive).unwrap();
    let activity = |kind: Kind| caches::active_in(kind, &proc);
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &activity);
    let blocked = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &activity,
        &until_deadline,
    );
    assert_eq!(blocked.skipped, 1);
    assert!(cache.join("data").exists());
    drop(lock);
    let run = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &activity,
        &until_deadline,
    );
    assert_eq!(run.removed, 1);
    assert!(lock_path.exists());
}

#[test]
fn a_cache_with_thousands_of_lock_files_is_cleaned_within_the_units_descriptor_limit() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    // Cleanup holds every lock file open while removing. The units allow
    // 65,536 descriptors (nix/module.nix); a soft limit of 1,024 failed
    // every Gradle cleanup with EMFILE.
    let limit = getrlimit(Resource::Nofile);
    let units = Rlimit {
        current: Some(65_536.min(limit.maximum.unwrap_or(u64::MAX))),
        maximum: limit.maximum,
    };
    setrlimit(Resource::Nofile, units).unwrap();
    let (_temp, config, cache, _proc) = shared_cache(".gradle/caches/9.0");
    for i in 0..3700 {
        let directory = cache.join((i % 37).to_string());
        fs::create_dir_all(&directory).unwrap();
        fs::write(directory.join(format!("{i}.lock")), "").unwrap();
    }
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &idle);
    let run = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &idle,
        &until_deadline,
    );
    assert_eq!((run.removed, run.skipped), (1, 0), "{:?}", run.details);
    assert!(!cache.join("data").exists());
    assert_eq!(files(&cache), 3700);
}

#[test]
fn cargo_registry_locks_are_probed_once_and_held_across_its_crates() {
    use rustix::fs::{FlockOperation, flock};
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = config(&home);
    let cargo = home.join(".cargo");
    let sources = cargo.join("registry/src/index.crates.io-0");
    let crates = ["a-1.0.0", "b-2.0.0", "c-0.1.0"].map(|name| sources.join(name));
    for krate in &crates {
        fs::create_dir_all(krate.join("src")).unwrap();
        fs::write(krate.join("Cargo.toml"), "[package]").unwrap();
        fs::write(krate.join("src/lib.rs"), "pub fn f() {}").unwrap();
    }
    for lock in [".package-cache", ".package-cache-mutate"] {
        fs::write(cargo.join(lock), "").unwrap();
    }
    // A Cargo holds the package cache through the inventory and the first
    // cleanup: every crate is held back alike, and skipped in one note.
    let cache = File::open(cargo.join(".package-cache")).unwrap();
    flock(&cache, FlockOperation::NonBlockingLockExclusive).unwrap();
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &idle);
    assert_eq!(preview.candidates.len(), 3);
    assert!(preview.candidates.iter().all(|c| c.activity_blocked));
    let skipped = run(
        &config,
        &preview,
        Trigger::Shutdown,
        at,
        &idle,
        &until_deadline,
    );
    assert_eq!(
        (skipped.removed, skipped.skipped),
        (0, 3),
        "{:?}",
        skipped.details
    );
    assert_eq!(skipped.details.len(), 1, "{:?}", skipped.details);
    assert!(skipped.details[0].starts_with("Cargo registry: 3 crates skipped"));
    // Free: taken once and held from the first crate to the last.
    drop(cache);
    let gone = || crates.iter().filter(|c| !c.join("src").exists()).count();
    let held = Cell::new(true);
    let expired = |_| {
        if (1..3).contains(&gone()) {
            let cache = File::open(cargo.join(".package-cache")).unwrap();
            let free = flock(&cache, FlockOperation::NonBlockingLockExclusive).is_ok();
            held.set(held.get() && !free);
        }
        false
    };
    let run = run(&config, &preview, Trigger::Shutdown, at, &idle, &expired);
    assert_eq!((run.removed, run.skipped), (6, 0), "{:?}", run.details);
    assert_eq!(gone(), 3);
    assert!(held.get());
    for lock in [".package-cache", ".package-cache-mutate"] {
        assert!(cargo.join(lock).is_file());
    }
}

#[test]
fn a_cleaned_cache_is_no_candidate_until_written_to_again() {
    use std::os::unix::fs::MetadataExt;
    // A Gradle cache keeps its lock files and gc.properties, and its
    // directories while they hold them.
    let (_temp, config, cache, _proc) = shared_cache(".gradle/caches/9.0");
    fs::create_dir_all(cache.join("hashes/empty")).unwrap();
    fs::write(cache.join("hashes/fileHashes.lock"), "").unwrap();
    fs::write(cache.join("hashes/fileHashes.bin"), "hashes").unwrap();
    fs::write(cache.join("gc.properties"), "").unwrap();
    let at = now() + 31 * DAY;
    let preview = measured(&config, at, &idle);
    assert_eq!(preview.candidates.len(), 1);
    let cleaned = run(
        &config,
        &preview,
        Trigger::Manual,
        at,
        &idle,
        &until_deadline,
    );
    assert_eq!(cleaned.removed, 2, "{:?}", cleaned.details);
    fs::create_dir_all(cache.join("hashes/empty")).unwrap();
    // Only kept files and an empty directory: measured, never offered.
    let emptied = measured(&config, at, &idle);
    assert!(emptied.candidates.is_empty(), "{:?}", emptied.candidates);
    let root = config.home.join(".gradle/caches");
    let row = emptied.usage.iter().find(|u| u.path == root).unwrap();
    let own = fs::metadata(&cache).unwrap().blocks() * 512;
    assert!(row.bytes >= own && own > 0, "{row:?}");
    // Written to again, it is a candidate again.
    fs::write(cache.join("hashes/fileHashes.bin"), "hashes").unwrap();
    let again = measured(&config, at, &idle);
    assert_eq!(again.candidates.len(), 1);
    assert_eq!(again.candidates[0].path, cache);
    assert!(again.candidates[0].eligible);
}

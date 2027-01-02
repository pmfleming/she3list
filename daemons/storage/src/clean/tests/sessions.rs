// Agent sessions: listed, and removed only when a request names one.
use super::*;

// Beside the two sessions, what is measured as usage only: other layouts,
// other names, symlinks.
fn with_decoys() -> Scratch {
    let scratch = Scratch::new();
    let (root, slug) = (&scratch.root, scratch.root.join("-p"));
    fs::create_dir_all(root.join("bundled-skills/2.1.331")).unwrap();
    fs::write(
        root.join("bundled-skills/2.1.331/SKILL.md"),
        vec![b's'; 9000],
    )
    .unwrap();
    fs::write(root.join(format!("cache-break-state-{SESSION}.json")), "{}").unwrap();
    let upper = SESSION.to_uppercase();
    for name in ["not-a-session", upper.as_str(), &SESSION[..35]] {
        fs::create_dir_all(slug.join(name)).unwrap();
        fs::write(slug.join(name).join("file"), "kept").unwrap();
    }
    let nested = scratch.session(SESSION).join("scratchpad").join(OTHER);
    fs::create_dir_all(&nested).unwrap();
    fs::create_dir_all(root.join(OTHER)).unwrap();
    let elsewhere = scratch.config.home.join("elsewhere");
    fs::create_dir_all(elsewhere.join(OTHER)).unwrap();
    let linked = "11111111-2222-4333-8444-555555555555";
    std::os::unix::fs::symlink(elsewhere.join(OTHER), slug.join(linked)).unwrap();
    std::os::unix::fs::symlink(&elsewhere, root.join("-linked")).unwrap();
    scratch
}

#[test]
fn agent_sessions_are_listed_and_left_alone_by_every_run_that_names_none() {
    let scratch = with_decoys();
    let root = &scratch.root;
    let at = now() + 31 * DAY;
    let snapshot = scratch.measured(at);
    let sessions = Scratch::sessions(&snapshot);
    // The older one first, and nobody knows which one that is.
    let mut paths: Vec<_> = sessions.iter().map(|c| c.path.clone()).collect();
    paths.sort();
    assert_eq!(paths, [scratch.session(SESSION), scratch.session(OTHER)]);
    for session in &sessions {
        // Its own owner, with size and last use, never reclaimable now.
        assert_eq!(session.project, session.path);
        assert!(session.bytes >= 9000 && session.newest > 0, "{session:?}");
        assert!(!session.eligible && !session.protected && !session.activity_blocked);
        assert_eq!(session.reason, Reason::OnRequest);
    }
    let usage = snapshot.usage.iter().find(|u| &u.path == root).unwrap();
    assert_eq!(usage.category, Category::AgentScratch);
    let listed: u64 = sessions.iter().map(|c| c.bytes).sum();
    assert!(usage.bytes >= listed + 9000, "{usage:?}");
    assert!(snapshot.candidates.iter().any(|c| c.eligible));
    // No unattended trigger, and no manual cleanup that names no owner,
    // touches a session, under pressure or not.
    for trigger in [
        Trigger::Shutdown,
        Trigger::Housekeeping,
        Trigger::Pressure,
        Trigger::Manual,
    ] {
        scratch.run(&snapshot, trigger, &[]);
        for id in [SESSION, OTHER] {
            assert!(scratch.session(id).join("scratchpad/notes.md").exists());
        }
    }
}

#[test]
fn a_named_agent_session_is_removed_and_a_changed_one_is_refused() {
    let scratch = with_decoys();
    let slug = scratch.root.join("-p");
    // Named, it goes, written just now or not; the other stays.
    let snapshot = scratch.measured(now());
    let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
    assert_eq!((run.removed, run.skipped), (1, 0), "{:?}", run.details);
    assert!(!scratch.session(SESSION).exists());
    assert!(scratch.session(OTHER).join("scratchpad/notes.md").exists());
    assert!(slug.join("not-a-session/file").exists());
    assert!(caches::recognized(
        &scratch.config,
        &Candidate::of(scratch.session(OTHER), "", Kind::AgentScratch)
    ));
    // Changed since the scan: refused like any other candidate.
    fs::write(scratch.session(OTHER).join("tasks/new"), "new").unwrap();
    let run = scratch.run(&snapshot, Trigger::Manual, &[OTHER]);
    assert_eq!((run.removed, run.skipped), (0, 1));
    assert!(noted(&run, "Artifact changed since scan"));
}

#[test]
fn an_agent_session_in_use_is_marked_and_refused() {
    type Uses = fn(&Path, &Path);
    let uses: [(&str, Uses); 6] = [
        ("its id on a command line", |process, _| {
            let command = format!("claude\0--session-id={SESSION}\0");
            fs::write(process.join("cmdline"), command).unwrap();
        }),
        ("its working directory", |process, session| {
            fs::write(process.join("cmdline"), "bash\0").unwrap();
            let cwd = session.join("scratchpad");
            std::os::unix::fs::symlink(cwd, process.join("cwd")).unwrap();
        }),
        ("an open file", |process, session| {
            fs::write(process.join("cmdline"), "bash\0").unwrap();
            fs::create_dir(process.join("fd")).unwrap();
            let file = session.join("scratchpad/notes.md");
            std::os::unix::fs::symlink(file, process.join("fd/3")).unwrap();
        }),
        (
            "a file in its memory that it has closed",
            |process, session| {
                fs::write(process.join("cmdline"), "bash\0").unwrap();
                let file = session.join("scratchpad/notes.md");
                let maps = format!(
                    "55d0c8a00000-55d0c8a21000 r--p 00000000 103:02 11 /bin/bash\n\
                 7f1000000000-7f1000001000 rw-p 00000000 00:00 0 \n\
                 7f1000002000-7f1000003000 rw-s 00000000 103:02 42     {}\n\
                 7ffc00000000-7ffc00021000 rw-p 00000000 00:00 0      [stack]\n",
                    file.display()
                );
                fs::write(process.join("maps"), maps).unwrap();
            },
        ),
        ("a process that cannot be read", |process, _| {
            fs::create_dir_all(process.join("cmdline")).unwrap();
        }),
        (
            "its id on a privileged process's command line",
            |process, _| {
                let command = format!("resume\0{SESSION}\0");
                fs::write(process.join("cmdline"), command).unwrap();
                deny_descriptors(process);
            },
        ),
    ];
    // What the kernel does for a process holding privileges the reader
    // lacks: its descriptors are refused.
    fn deny_descriptors(process: &Path) {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir(process.join("fd")).unwrap();
        fs::set_permissions(process.join("fd"), fs::Permissions::from_mode(0o000)).unwrap();
    }
    fn allow_descriptors(process: &Path) {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(process.join("fd"), fs::Permissions::from_mode(0o700));
    }
    // Such a process that does not name a session uses none.
    let scratch = Scratch::new();
    let privileged = scratch.proc.join("789");
    fs::create_dir(&privileged).unwrap();
    fs::write(privileged.join("cmdline"), "Hyprland\0").unwrap();
    deny_descriptors(&privileged);
    let snapshot = scratch.measured(now());
    assert!(
        Scratch::sessions(&snapshot)
            .iter()
            .all(|c| !c.activity_blocked)
    );
    allow_descriptors(&privileged);
    for (case, uses) in uses {
        let scratch = Scratch::new();
        let process = scratch.proc.join("456");
        fs::create_dir(&process).unwrap();
        uses(&process, &scratch.session(SESSION));
        let snapshot = scratch.measured(now());
        let sessions = Scratch::sessions(&snapshot);
        let in_use = |id: &str| {
            let session = sessions.iter().find(|c| c.path == scratch.session(id));
            let session = session.unwrap();
            assert!(!session.eligible, "{case}");
            (
                session.activity_blocked,
                session.reason == Reason::Held(Held::SessionInUse),
            )
        };
        assert_eq!(in_use(SESSION), (true, true), "{case}");
        let everything = case.contains("cannot be read");
        assert_eq!(in_use(OTHER), (everything, everything), "{case}");
        let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
        assert_eq!((run.removed, run.skipped), (0, 1), "{case}");
        assert!(
            noted(&run, "In use by an agent session"),
            "{case}: {:?}",
            run.details
        );
        assert!(
            scratch
                .session(SESSION)
                .join("scratchpad/notes.md")
                .exists()
        );
        // Once that process is gone the same request removes it.
        allow_descriptors(&process);
        fs::remove_dir_all(&process).unwrap();
        let run = scratch.run(&snapshot, Trigger::Manual, &[SESSION]);
        assert_eq!(
            (run.removed, run.skipped),
            (1, 0),
            "{case}: {:?}",
            run.details
        );
        assert!(!scratch.session(SESSION).exists(), "{case}");
    }
}

#[test]
fn what_a_process_has_in_its_memory_is_in_use_however_it_is_called() {
    // As the kernel writes it: a name with a space, one with a line feed, one without a file.
    let scratch = Scratch::new();
    let maps = "7f1-7f2 rw-s 00000000 103:02 42     /a b/one\n\
                7f1-7f2 rw-s 00000000 103:02 43     /c\\012d/two\n\
                7f1-7f2 rw-s 00000000 103:02 44     /e/three (deleted)\n";
    fs::write(scratch.proc.join("123/maps"), maps).unwrap();
    let processes = caches::Processes::read(&scratch.proc);
    for path in ["/a b", "/c\nd/two", "/e/three"] {
        assert!(processes.inside(Path::new(path)), "{path:?}");
    }
    assert!(!processes.inside(Path::new("/f")));
    // And a real one, which has nothing but its program there.
    let mut real = std::process::Command::new("sleep")
        .arg("60")
        .spawn()
        .unwrap();
    let program = loop {
        let program = fs::read_link(format!("/proc/{}/exe", real.id())).unwrap();
        if program != std::env::current_exe().unwrap() {
            break program;
        }
    };
    let found = caches::Processes::read(Path::new("/proc")).inside(&program);
    real.kill().unwrap();
    real.wait().unwrap();
    assert!(found, "{}", program.display());
}

// What a session may point at outside itself, and must leave as it was.
const OUTSIDE: [(&str, &str); 5] = [
    ("keep.txt", "kept"),
    ("dir/inner.txt", "inner"),
    ("hard.txt", "linked"),
    ("repo.git/HEAD", "ref: refs/heads/main"),
    ("repo.git/objects/blob", "object"),
];
// A session entangled with what lies outside it: symlinks and a hard link out,
// a nested repository, a worktree and a link to a repository outside, lock
// files, a socket and a FIFO. The directory outside.
fn entangled(scratch: &Scratch) -> PathBuf {
    use std::os::unix::fs::symlink;
    let session = scratch.session(SESSION);
    let outside = scratch.config.home.join("outside");
    fs::create_dir_all(outside.join("dir")).unwrap();
    fs::create_dir_all(outside.join("repo.git/objects")).unwrap();
    for (name, contents) in OUTSIDE {
        fs::write(outside.join(name), contents).unwrap();
    }
    symlink(outside.join("keep.txt"), session.join("tasks/a.output")).unwrap();
    symlink(outside.join("dir"), session.join("dir-link")).unwrap();
    fs::hard_link(outside.join("hard.txt"), session.join("hard")).unwrap();
    // A nested repository, a worktree and a link pointing at a repository
    // outside, and source manifests and lock files beside them.
    let repo = session.join("scratchpad/repo");
    fs::create_dir_all(repo.join(".git/objects/ab")).unwrap();
    for name in [
        ".git/HEAD",
        ".git/objects/ab/cd",
        "Cargo.toml",
        "package.json",
    ] {
        fs::write(repo.join(name), name).unwrap();
    }
    for name in ["Cargo.lock", "index.lock"] {
        fs::write(repo.join(name), name).unwrap();
    }
    fs::create_dir_all(session.join("scratchpad/worktree")).unwrap();
    let gitdir = format!("gitdir: {}", outside.join("repo.git").display());
    fs::write(session.join("scratchpad/worktree/.git"), gitdir).unwrap();
    fs::create_dir_all(session.join("scratchpad/linked")).unwrap();
    symlink(
        outside.join("repo.git"),
        session.join("scratchpad/linked/.git"),
    )
    .unwrap();
    // A socket and a FIFO a session left behind.
    let socket = std::os::unix::net::UnixListener::bind(session.join("s")).unwrap();
    drop(socket);
    rustix::fs::mknodat(
        rustix::fs::CWD,
        session.join("fifo"),
        rustix::fs::FileType::Fifo,
        rustix::fs::Mode::RUSR | rustix::fs::Mode::WUSR,
        0,
    )
    .unwrap();
    outside
}

#[test]
fn a_named_session_is_unlinked_without_following_anything_out_of_it() {
    let scratch = Scratch::new();
    let session = scratch.session(SESSION);
    let outside = entangled(&scratch);
    let snapshot = scratch.measured(now());
    let listed = Scratch::sessions(&snapshot);
    let candidate = listed.iter().find(|c| c.path == session).unwrap();
    assert!(!candidate.protected, "{candidate:?}");
    // Stopped after one unlink. It is out of its place, and nothing of it was followed.
    let before = files(&session);
    let expired = |_| !session.exists() && on_its_way(&scratch.config) < before;
    let named = [session.clone()];
    let stopped = {
        let holder = Owner::assumed(&scratch.config);
        let cleanup = Cleanup {
            owners: Owners::Only(&named),
            activity: &idle,
            expired: &expired,
            available: &plenty,
            proc: &scratch.proc,
            ..Cleanup::live(&holder)
        };
        let cancel = AtomicBool::new(false);
        let policy = &scratch.config.policy;
        let run = cleanup.run(policy, &snapshot, Trigger::Manual, &cancel, 60, now());
        run.unwrap()
    };
    assert_eq!(stopped.partial, vec![session.clone()], "{stopped:?}");
    assert_eq!((stopped.removed, session.exists()), (1, false));
    assert_eq!(on_its_way(&scratch.config), before - 1);
    // Somebody has named it. What is left of it goes with the next cleanup, whoever asks.
    scratch.run(&snapshot, Trigger::Manual, &[OTHER]);
    assert_eq!(on_its_way(&scratch.config), 0);
    assert!(!scratch.session(OTHER).exists());
    for (name, contents) in OUTSIDE {
        assert_eq!(fs::read_to_string(outside.join(name)).unwrap(), contents);
    }
}

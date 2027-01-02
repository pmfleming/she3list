use super::{Course, Done, INVENTORY, Limits, Pace, QUIET, Storage, Work};
use crate::{
    model::{
        Advisory, Candidate, Category, Config, DAY, GIB, Held, Kind, Observed, Policy, Reason, Run,
        Snapshot, Space, Trigger, Usage, now, plan,
    },
    scan,
    state::{Kept, made as state},
};
use shelllist_daemon_core::{
    field_name,
    socket::{NotDone, Refused, Rule},
};
use std::{
    fs,
    os::unix::fs::PermissionsExt as _,
    path::{Path, PathBuf},
    sync::{Arc, atomic::AtomicBool, mpsc},
    time::{Duration, Instant},
};
use storage_api::{
    model::{About, BegunBy, Detail, Doing, RootsIn, Selection, State},
    params::{CleanParams, MOST_OWNERS},
    refusals::{Busy, NotCleaned},
};
use tempfile::TempDir;

// A month from now, so that a fixture written just now is past retention
// when cleanup measures its last use again (ctime cannot be backdated).
pub(super) fn next_month() -> u64 {
    now() + 31 * DAY
}
pub(super) fn fixture() -> (TempDir, Config) {
    let temp = tempfile::tempdir().unwrap();
    let home = temp.path().canonicalize().unwrap();
    let config = Config {
        home: home.clone(),
        workspace_roots: vec![home.join("Projects")],
        observation_roots: vec![],
        agent_scratch: None,
        state_directory: None,
        policy: Policy::default(),
    };
    fs::create_dir(home.join("Projects")).unwrap();
    (temp, config)
}
pub(super) fn profile(config: &Config) -> PathBuf {
    let profile = config.workspace_roots[0].join("p/target/debug");
    fs::create_dir_all(profile.join("deps")).unwrap();
    fs::write(profile.join(".cargo-lock"), "").unwrap();
    fs::write(profile.join("deps/artifact"), "artifact").unwrap();
    profile
}
pub(super) fn artifact(profile: &Path) -> bool {
    profile.join("deps/artifact").exists()
}
// An inventory that is saved, planned at `at`.
pub(super) fn measured(config: &Config, at: u64) -> Snapshot {
    let cancel = AtomicBool::new(false);
    let mut shown = scan::scan(config, &config.policy, &cancel).unwrap();
    plan(&mut shown, &config.policy, at, Trigger::Manual, u64::MAX);
    state::save_snapshot(config, &shown);
    shown
}
fn saved(config: &Config) -> Option<Snapshot> {
    state::load(config, Kept::Snapshot)
}
fn set_aside(config: &Config, name: &str) -> usize {
    let names = fs::read_dir(state::directory(config)).unwrap().flatten();
    let aside = format!("{name}.unreadable-");
    names
        .filter(|it| it.file_name().to_string_lossy().starts_with(&aside))
        .count()
}
// The disk of this machine must not be under pressure for it.
fn no_floor() -> Policy {
    Policy {
        min_free_gib: 1,
        target_free_gib: 1,
        ..Policy::default()
    }
}
pub(super) fn automatic() -> Policy {
    Policy {
        auto_enabled: true,
        ..no_floor()
    }
}
pub(super) async fn settled(storage: &Storage) -> State {
    let idle = storage.idle();
    tokio::time::timeout(Duration::from_secs(60), idle)
        .await
        .expect("the work did not end");
    let state = storage.state();
    assert_eq!(state.work, None);
    state
}
// The daemon after this one. The thread of its last work may have it a little longer.
pub(super) async fn next_daemon(storage: Arc<Storage>, clock: fn() -> u64) -> Arc<Storage> {
    let config = storage.config().clone();
    drop(storage);
    for _ in 0..1000 {
        match Storage::with_clock(config.clone(), clock) {
            Ok(storage) => return storage,
            Err(_) => tokio::time::sleep(Duration::from_millis(10)).await,
        }
    }
    panic!("the state is not free")
}
// Work that lasts until it is told to end.
pub(super) fn occupy(storage: &Arc<Storage>, doing: Doing, begun_by: BegunBy) {
    let mut view = storage.view();
    storage.begin(&mut view, Work { doing, begun_by }, |_, course| {
        while !course.cancelled() {
            std::thread::sleep(Duration::from_millis(1));
        }
        Done::measured(None, Err(anyhow::anyhow!("Stopped")))
    });
}

fn publish(storage: &Storage, done: Done) {
    storage.publish(done, &Course::default(), Duration::ZERO);
}

// What is done.

#[tokio::test]
async fn a_cleanup_removes_what_was_looked_at_and_is_recorded() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    let shown = measured(&config, next_month());
    assert!(shown.candidates[0].eligible);
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    assert_eq!(storage.history(), []);
    storage.clean(CleanParams::all(&shown.revision)).unwrap();
    let state = settled(&storage).await;
    assert_eq!(state.error, None);
    let history = storage.history();
    assert_eq!(history.len(), 1);
    let run = &history[0];
    assert_eq!((run.trigger, run.removed), (Trigger::Manual, 1), "{run:?}");
    assert_eq!(state.last_run.as_ref(), Some(&run.id));
    assert!(!artifact(&profile) && profile.join(".cargo-lock").exists());
    // What is left was measured again.
    let inventory = storage.inventory().unwrap();
    assert_eq!(state.inventory.as_ref(), Some(&inventory.revision));
    assert_ne!(inventory.revision, shown.revision);
    assert_eq!(saved(&config).unwrap().revision, inventory.revision);
    // An inventory alone deletes nothing and records no run.
    storage.scan().unwrap();
    let state = settled(&storage).await;
    assert_ne!(state.inventory, Some(inventory.revision));
    assert!(storage.inventory().unwrap().complete);
    assert_eq!(storage.history(), history);
}

#[tokio::test]
async fn a_cleanup_judges_last_use_again_by_its_own_time() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    // Shown as aged out, and written just now.
    let mut shown = measured(&config, next_month());
    shown.candidates[0].newest = 1;
    state::save_snapshot(&config, &shown);
    let storage = Storage::new(config).unwrap();
    storage.clean(CleanParams::all(shown.revision)).unwrap();
    assert_eq!(settled(&storage).await.error, None);
    let run = &storage.history()[0];
    assert_eq!((run.removed, run.skipped), (0, 1));
    assert!(run.details[0].ends_with("Used since scan"), "{run:?}");
    assert!(artifact(&profile));
}

#[tokio::test]
async fn a_cleanup_is_for_the_inventory_and_the_owners_it_names() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    let shown = measured(&config, now());
    let project = shown.candidates[0].project.clone();
    let storage = Storage::new(config.clone()).unwrap();
    let clean = |revision: &str, owners: Vec<PathBuf>| {
        storage.clean(CleanParams {
            revision: revision.into(),
            owners: Some(owners),
        })
    };
    let refused = |rule| {
        let field = field_name!("owners");
        Err(Refused::Invalid { field, rule })
    };
    assert_eq!(clean(&shown.revision, vec![]), refused(Rule::Empty));
    let most = MOST_OWNERS as u32;
    let too_many = vec![project.clone(); MOST_OWNERS + 1];
    let length = Rule::Length { least: 1, most };
    assert_eq!(clean(&shown.revision, too_many), refused(length));
    let owner = config.home.join("elsewhere");
    assert_eq!(
        clean(&shown.revision, vec![project.clone(), owner.clone()]),
        Err(Refused::Said(NotCleaned::UnknownOwner { owner }))
    );
    assert_eq!(
        clean("older", vec![project.clone()]),
        Err(Refused::Said(NotCleaned::PreviewChanged))
    );
    // Nothing of it was begun.
    assert_eq!(storage.state().work, None);
    assert!(artifact(&profile) && storage.history().is_empty());
    clean(&shown.revision, vec![project]).unwrap();
    assert_eq!(settled(&storage).await.error, None);
    assert_eq!(storage.history()[0].trigger, Trigger::Manual);
}

#[test]
fn nothing_is_cleaned_before_something_was_measured() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config).unwrap();
    assert_eq!(storage.inventory(), None);
    assert_eq!(
        storage.clean(CleanParams::all("")),
        Err(Refused::Said(NotCleaned::PreviewChanged))
    );
}

#[tokio::test]
async fn one_thing_goes_on_at_a_time_until_it_is_told_to_end() {
    let (_temp, config) = fixture();
    let shown = measured(&config, now());
    let storage = Storage::new(config.clone()).unwrap();
    assert!(!storage.cancel());
    for doing in [Doing::Inventory, Doing::Cleanup] {
        occupy(&storage, doing, BegunBy::Person);
        let begun_by = BegunBy::Person;
        assert_eq!(storage.state().work, Some(Work { doing, begun_by }));
        let running = Err(Refused::Said(Busy::Running));
        assert_eq!(storage.scan(), running);
        assert_eq!(
            storage.clean(CleanParams::all(&shown.revision)),
            Err(Refused::Said(NotCleaned::Running))
        );
        let refused = storage.set_policy(automatic());
        assert_eq!(refused, Err(Refused::Said(Busy::Running)));
        assert_eq!(state::policy(&config), Policy::default());
        // What is known stays there to read.
        assert_eq!(storage.inventory().unwrap().revision, shown.revision);
        // Who ended it knows why it did not come to its end.
        assert!(storage.cancel());
        assert_eq!(settled(&storage).await.error, None);
    }
    assert!(!storage.cancel());
    // A person who ends what a person began wants nothing else to wait.
    assert_eq!(storage.view().quiet_since, None);
}

#[tokio::test]
async fn work_that_fails_or_breaks_off_says_so_and_ends() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config).unwrap();
    let work = Work {
        doing: Doing::Inventory,
        begun_by: BegunBy::Person,
    };
    let fail = |_: &Storage, _: &Course| {
        let cause = anyhow::anyhow!("no room").context("Not measured");
        Done::measured(None, Err(cause))
    };
    storage.begin(&mut storage.view(), work, fail);
    let state = settled(&storage).await;
    assert_eq!(state.error.as_deref(), Some("Not measured: no room"));
    storage.begin(&mut storage.view(), work, |_, _| panic!("made to fail"));
    let state = settled(&storage).await;
    assert!(state.error.unwrap().starts_with("The work broke off"));
    // The next one may begin, and its outcome takes the place of that.
    storage.scan().unwrap();
    assert_eq!(settled(&storage).await.error, None);
}

#[test]
fn a_cleanup_whose_history_could_not_be_saved_is_shown_and_not_lost() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config).unwrap();
    let run = Run::begun("unsaved".into(), Trigger::Manual, 1);
    publish(&storage, Done::measured(Some(run.clone()), Ok(None)));
    assert_eq!(storage.history(), [run]);
    let error = storage.state().error.unwrap();
    assert_eq!(
        error,
        "The cleanup went through, but its record was not saved"
    );
    // One that a person or its time has ended did not go through.
    for (cancelled, timed_out) in [(true, false), (false, true)] {
        let run = Run {
            cancelled,
            timed_out,
            ..Run::begun("stopped".into(), Trigger::Manual, 1)
        };
        publish(&storage, Done::measured(Some(run), Ok(None)));
        let error = storage.state().error.unwrap();
        assert_eq!(error, "The cleanup has ended, but its record was not saved");
    }
}

#[test]
fn what_could_not_be_saved_after_a_cleanup_does_not_look_like_a_cleanup_that_failed() {
    let full = || anyhow::Error::from(std::io::Error::from_raw_os_error(28)).context("save");
    let (_temp, config) = fixture();
    let storage = Storage::new(config.clone()).unwrap();
    let mut run = Run::begun("unsaved".into(), Trigger::Manual, 1);
    let error = |run: &Run, why| {
        publish(&storage, Done::measured(Some(run.clone()), Err(why)));
        storage.state().error.unwrap()
    };
    let said = error(&run, full());
    let begins = "The cleanup went through, but only its record and the inventory after it \
                  could not be saved: save: No space left on device";
    assert!(said.starts_with(begins), "{said}");
    let said = error(&run, anyhow::anyhow!("no"));
    let begins = "The cleanup went through, but its record was not saved, and there is no new \
                  inventory after it: no";
    assert_eq!(said, begins);
    run.timed_out = true;
    let said = error(&run, full());
    assert!(
        said.starts_with("The cleanup has ended, but only"),
        "{said}"
    );
}

// A policy, and a whole piece of work, make the room for a full disk anew. Who looks at it in
// the middle of that sees something half made.
#[tokio::test]
async fn a_look_at_the_reserve_during_which_it_was_made_anew_says_nothing() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config).unwrap();
    let half = || Some("half made".to_owned());
    assert_eq!(storage.state_with(half).no_reserve, half());
    let during_a_policy = storage.state_with(|| {
        assert!(storage.set_policy(automatic()).is_ok());
        half()
    });
    assert_eq!(during_a_policy.no_reserve, None);
    let during_work = storage.state_with(|| {
        let work = Work {
            doing: Doing::Inventory,
            begun_by: BegunBy::Person,
        };
        let done = |_: &Storage, _: &Course| Done::measured(None, Ok(None));
        storage.begin(&mut storage.view(), work, done);
        // Also when it is over by then.
        while storage.view().running.is_some() {
            std::thread::sleep(Duration::from_millis(1));
        }
        half()
    });
    assert_eq!(during_work.no_reserve, None);
    // Also when that broke off in the middle, and perhaps with the reserve given up.
    let during_a_fault = storage.state_with(|| {
        let work = Work {
            doing: Doing::Cleanup,
            begun_by: BegunBy::Person,
        };
        storage.begin(&mut storage.view(), work, |_, _| panic!("made to fail"));
        while storage.view().running.is_some() {
            std::thread::sleep(Duration::from_millis(1));
        }
        half()
    });
    assert_eq!(during_a_fault.no_reserve, None);
    assert_eq!(storage.state_with(half).no_reserve, half());
}

#[tokio::test]
async fn a_preview_that_is_not_in_its_file_any_more_is_refused() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    let shown = measured(&config, next_month());
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    let changed = Err(Refused::Said(NotCleaned::PreviewChanged));
    // Another one has taken its place between two looks at it.
    let other = Snapshot {
        revision: "other".into(),
        ..shown.clone()
    };
    state::save_snapshot(&config, &other);
    assert_eq!(storage.clean(CleanParams::all(&shown.revision)), changed);
    settled(&storage).await;
    assert!(artifact(&profile));
    // From then on that is what there is to look at.
    assert_eq!(storage.inventory().unwrap().revision, "other");
    // And none at all.
    fs::remove_file(state::file(&config, Kept::Snapshot)).unwrap();
    assert_eq!(storage.clean(CleanParams::all("other")), changed);
    settled(&storage).await;
    assert!(artifact(&profile) && storage.history().is_empty());
    assert_eq!(storage.inventory(), None);
}

#[tokio::test]
async fn a_preview_holds_only_for_the_policy_it_was_made_under() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    let shown = measured(&config, next_month());
    let changed = Err(Refused::Said(NotCleaned::PreviewChanged));
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    let policy = Policy {
        retention_days: 15,
        ..Policy::default()
    };
    // The policy is saved, and there is no room for the inventory with its new plan.
    state::FULL.with_borrow_mut(|full| *full = vec![Kept::Snapshot.name()]);
    let set = storage.set_policy(policy.clone());
    state::FULL.with_borrow_mut(Vec::clear);
    assert_eq!(set, Ok(policy.clone()));
    let unsaved = storage.inventory().unwrap().revision;
    for revision in [&shown.revision, &unsaved] {
        assert_eq!(storage.clean(CleanParams::all(revision)), changed);
        settled(&storage).await;
        assert!(artifact(&profile));
    }
    // The same with the daemon that comes after it.
    state::save_snapshot(&config, &shown);
    let storage = next_daemon(storage, next_month).await;
    assert_eq!(storage.state().policy, policy);
    assert_eq!(storage.clean(CleanParams::all(&shown.revision)), changed);
    settled(&storage).await;
    assert!(artifact(&profile) && storage.history().is_empty());
    // What was measured is still there, with the plan of the policy that holds.
    let planned = storage.inventory().unwrap();
    assert_ne!(planned.revision, shown.revision);
    assert_eq!(saved(&config).unwrap().revision, planned.revision);
    storage.clean(CleanParams::all(planned.revision)).unwrap();
    assert_eq!(settled(&storage).await.error, None);
    assert!(!artifact(&profile));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn it_is_idle_only_when_nothing_goes_on() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config).unwrap();
    let work = Work {
        doing: Doing::Cleanup,
        begun_by: BegunBy::Person,
    };
    let differs = || {
        let view = storage.view();
        let running = view.running.is_some();
        assert_eq!(*storage.busy.borrow(), running);
        running
    };
    for _ in 0..500 {
        let nothing = |_: &Storage, _: &Course| Done::measured(None, Ok(None));
        storage.begin(&mut storage.view(), work, nothing);
        while differs() {}
    }
}

#[test]
fn history_and_what_a_run_says_about_itself_stay_within_their_bounds() {
    let (_temp, config) = fixture();
    let run = |id: String| Run {
        removed: 1,
        ..Run::begun(id, Trigger::Manual, 1)
    };
    for number in 0..60 {
        state::record(&config, &run(number.to_string()));
    }
    let storage = Storage::new(config.clone()).unwrap();
    assert_eq!(storage.history().len(), 50);
    let unsaved = Done::measured(Some(run("unsaved".into())), Ok(None));
    publish(&storage, unsaved);
    let history = storage.history();
    assert_eq!((history.len(), history[0].id.as_str()), (50, "unsaved"));
    drop(storage);
    // A daemon that died during a cleanup that had much to say.
    let dead = Run {
        details: vec!["skipped".into(); 64],
        ..run("dead".into())
    };
    state::save(&config, Kept::Running, &dead);
    state::recover(&config);
    let recorded = &state::history(&config)[0];
    assert_eq!((recorded.id.as_str(), recorded.details.len()), ("dead", 64));
    assert_eq!(recorded.details_left_out, 1);
    assert!(recorded.details[63].starts_with("Previous cleanup interrupted"));
}

// The policy.

#[test]
fn a_change_of_the_policy_keeps_what_was_measured_and_asks_for_another_look() {
    let (_temp, config) = fixture();
    let original = Snapshot {
        revision: "previous".into(),
        scanned_at: 123,
        complete: true,
        ..Default::default()
    };
    state::save_snapshot(&config, &original);
    let storage = Storage::new(config.clone()).unwrap();
    let policy = storage.state().policy;
    assert_eq!(storage.set_policy(policy.clone()), Ok(policy.clone()));
    assert_eq!(saved(&config).unwrap().revision, "previous");
    let policy = Policy {
        shutdown_enabled: true,
        ..policy
    };
    assert_eq!(storage.set_policy(policy.clone()), Ok(policy.clone()));
    let kept = saved(&config).unwrap();
    assert_eq!(kept.scanned_at, 123);
    assert_ne!(kept.revision, "previous");
    let state = storage.state();
    assert_eq!(
        (&state.policy, state.inventory),
        (&policy, Some(kept.revision))
    );
    assert_eq!(state::policy(&config), policy);
    assert_eq!(
        storage.clean(CleanParams::all("previous")),
        Err(Refused::Said(NotCleaned::PreviewChanged))
    );
}

#[test]
fn a_policy_that_breaks_a_rule_changes_nothing_and_one_that_has_no_room_is_not_taken() {
    let (_temp, config) = fixture();
    let shown = measured(&config, now());
    let storage = Storage::new(config.clone()).unwrap();
    let broken = Policy {
        warm_hours: 0,
        ..automatic()
    };
    let field = field_name!("warm_hours");
    let (least, most) = (1, 720);
    let rule = Rule::Range { least, most };
    assert_eq!(
        storage.set_policy(broken),
        Err(Refused::Invalid { field, rule })
    );
    state::FULL.with_borrow_mut(|full| *full = vec!["policy.json"]);
    let refused = storage.set_policy(automatic());
    state::FULL.with_borrow_mut(Vec::clear);
    assert!(
        matches!(refused, Err(Refused::Failed { .. })),
        "{refused:?}"
    );
    let state = storage.state();
    assert_eq!(state.policy, Policy::default());
    assert_eq!(state.inventory, Some(shown.revision));
    assert!(state.switched_off.is_some());
    assert_eq!(state::policy(&config), Policy::default());
}

#[test]
fn a_missing_corrupt_or_invalid_policy_leaves_every_switch_off() {
    let (_temp, mut config) = fixture();
    // A switch that is on in the configuration permits nothing.
    config.policy = Policy {
        shutdown_enabled: true,
        auto_enabled: true,
        units_enabled: true,
        ..Policy::default()
    };
    let off = Policy::default();
    assert_eq!(state::policy(&config), off);
    let armed = Policy {
        min_free_gib: 20,
        target_free_gib: 40,
        ..config.policy.clone()
    };
    let path = state::file(&config, Kept::Policy);
    // What there is when it is saved, changed in one place.
    state::save_policy(&config, &armed);
    let whole = fs::read_to_string(&path).unwrap();
    let but = |from: &str, to: &str| {
        assert!(whole.contains(from), "{from} in {whole}");
        whole.replacen(from, to, 1)
    };
    let unusable = [
        "{".into(),
        String::new(),
        but(r#""min_free_gib":20"#, r#""min_free_gib":50"#),
        but(r#""min_free_gib":20"#, r#""min_free_gib":0"#),
        but(r#""unit_retention_days":7"#, r#""unit_retention_days":1"#),
        // Another format, or none.
        but(r#""format":3"#, r#""format":2"#),
        but(r#""format":3,"#, ""),
        // A field too few, and one too many.
        but(r#""warm_hours":24,"#, ""),
        but(r#""warm_hours":24,"#, r#""warm_hours":24,"new":1,"#),
        but(r#""generation":1,"#, ""),
    ];
    for unusable in &unusable {
        state::save_policy(&config, &armed);
        assert_eq!(state::policy(&config), armed);
        fs::write(&path, unusable).unwrap();
        // It is written down that everything is off: the next read is no wiser.
        for _ in 0..2 {
            assert_eq!(state::policy(&config), off, "{unusable}");
        }
    }
    assert_eq!(set_aside(&config, "policy.json"), unusable.len());
    // The daemon starts with everything off when nothing usable is saved, and says why.
    let storage = Storage::new(config).unwrap();
    let state = storage.state();
    assert_eq!((state.policy, state.at_shutdown), (off, None));
    let why = state.switched_off.expect("it does not say why");
    assert!(why.contains("cannot be read"), "{why}");
    // Until somebody says again what they want.
    storage.set_policy(armed.clone()).unwrap();
    let state = storage.state();
    assert_eq!((state.policy, state.switched_off), (armed, None));
}

// What is known.

#[test]
fn the_state_says_what_the_end_of_the_session_would_take_beyond_the_inventory() {
    let (_temp, config) = fixture();
    // In use when it was measured: the plan keeps it, and the end looks again.
    let candidate = Candidate {
        bytes: 4096,
        newest: 1,
        activity_blocked: true,
        reason: Reason::Held(Held::Building),
        ..Candidate::of(
            config.home.join("Projects/p/target/debug"),
            config.home.join("Projects/p"),
            Kind::Cargo,
        )
    };
    let snapshot = Snapshot {
        revision: "measured".into(),
        candidates: vec![candidate],
        ..Default::default()
    };
    state::save_snapshot(&config, &snapshot);
    let storage = Storage::new(config).unwrap();
    assert_eq!(storage.state().at_shutdown, None);
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    storage.set_policy(armed).unwrap();
    assert!(!storage.inventory().unwrap().candidates[0].eligible);
    let selection = Selection {
        bytes: 4096,
        candidates: 1,
    };
    assert_eq!(storage.state().at_shutdown, Some(selection));
}

#[test]
fn the_state_has_the_space_of_now_also_without_an_inventory() {
    let (_temp, config) = fixture();
    let state = Storage::new(config.clone()).unwrap().state();
    assert_eq!(state.inventory, None);
    let live = state.live.unwrap();
    let disk = rustix::fs::statvfs(&config.home).unwrap();
    assert_eq!(live.total, disk.f_blocks * disk.f_frsize);
    // Used counts reserved blocks; available excludes them. Others may
    // write meanwhile, so compare within a margin.
    let near = |a: u64, b: u64| a.abs_diff(b) < GIB;
    let used = (disk.f_blocks - disk.f_bfree) * disk.f_frsize;
    assert!(near(live.used, used), "{live:?}");
    assert!(near(live.available, disk.f_bavail * disk.f_frsize));
    assert!(live.used + live.available <= live.total, "{live:?}");
}

#[test]
fn what_was_measured_is_shown_as_it_was_and_nothing_is_measured_for_an_answer() {
    let (_temp, mut config) = fixture();
    let observed = config.home.join("system");
    fs::create_dir_all(&observed).unwrap();
    config.observation_roots = vec![observed.clone()];
    let row = |path: &Path, category: Category, bytes: u64| Usage {
        path: path.into(),
        category,
        bytes,
        partial: false,
        unreadable: 0,
        measured_at: 100,
    };
    let snapshot = Snapshot {
        revision: "saved".into(),
        scanned_at: 100,
        complete: true,
        filesystem: Space {
            total: 9 * GIB,
            used: 5 * GIB,
            available: 3 * GIB,
        },
        usage: vec![
            row(Path::new("/"), Category::NotMeasured, 4 * GIB),
            row(&observed, Category::ManagedElsewhere, GIB),
        ],
        advisories: vec![Advisory {
            about: About::NixGcRoots(RootsIn::Workspace),
            count: 637,
            bytes: None,
            details: vec![Detail {
                path: "/home/u/Projects/p".into(),
                count: 637,
                bytes: None,
            }],
            partial: false,
        }],
        ..Default::default()
    };
    state::save_snapshot(&config, &snapshot);
    // The disk now differs from what was measured.
    fs::write(observed.join("data"), vec![1u8; 1 << 20]).unwrap();
    let storage = Storage::new(config.clone()).unwrap();
    for _ in 0..2 {
        assert_eq!(storage.inventory(), Some(snapshot.inventory()));
        let state = storage.state();
        assert_eq!(state.advisories, snapshot.advisories);
        assert_eq!(state.inventory.as_deref(), Some("saved"));
        assert_eq!(state.work, None);
    }
    assert_eq!(saved(&config).unwrap().usage, snapshot.usage);
}

#[test]
fn state_that_cannot_be_read_is_set_aside_and_everything_is_off() {
    let (_temp, config) = fixture();
    let files = [
        (Kept::Snapshot, "garbage"),
        (Kept::Policy, "{"),
        (Kept::History, "[1,"),
        (Kept::Running, "nope"),
    ];
    // The folder is one of this daemon.
    state::save_policy(&config, &Policy::default());
    for (name, contents) in files {
        fs::write(state::file(&config, name), contents).unwrap();
    }
    let storage = Storage::new(config.clone()).unwrap();
    let state = storage.state();
    assert_eq!((state.inventory, state.at_shutdown), (None, None));
    assert_eq!(state.policy, Policy::default());
    assert_eq!((state.last_run, state.leftovers), (None, vec![]));
    assert!(storage.inventory().is_none() && storage.history().is_empty());
    for (name, _) in files {
        assert_eq!(set_aside(&config, name.name()), 1, "{name:?}");
    }
}

#[test]
fn a_cleanup_that_died_with_its_daemon_is_in_the_history_of_the_next() {
    let (_temp, config) = fixture();
    let checkpoint = state::file(&config, Kept::Running);
    let dead = Run {
        removed: 7,
        ..Run::begun("dead".into(), Trigger::Pressure, 5)
    };
    state::save(&config, Kept::Running, &dead);
    let history = Storage::new(config).unwrap().history();
    assert_eq!(history.len(), 1);
    assert_eq!((history[0].removed, history[0].cancelled), (7, true));
    assert!(!checkpoint.exists());
}

#[test]
fn what_an_older_daemon_has_left_is_neither_read_nor_touched() {
    let (_temp, config) = fixture();
    let older = config.home.join(".local/state/storage-daemon");
    fs::create_dir_all(&older).unwrap();
    let armed =
        r#"{"shutdown_enabled":true,"auto_enabled":true,"units_enabled":true,"warm_hours":2}"#;
    let files = [
        ("policy.json", armed),
        ("history.json", "[]"),
        ("snapshot.json", "{}"),
    ];
    for (name, contents) in &files {
        fs::write(older.join(name), contents).unwrap();
    }
    let storage = Storage::new(config).unwrap();
    let state = storage.state();
    assert_eq!(state.policy, Policy::default());
    assert_eq!((state.inventory, state.last_run), (None, None));
    let policy = Policy {
        retention_days: 20,
        ..Policy::default()
    };
    storage.set_policy(policy).unwrap();
    for (name, contents) in &files {
        assert_eq!(fs::read_to_string(older.join(name)).unwrap(), *contents);
    }
    assert_eq!(fs::read_dir(&older).unwrap().count(), files.len());
}

#[test]
fn a_folder_of_an_older_daemon_is_refused_wherever_it_is_named() {
    let armed = r#"{"shutdown_enabled":true,"auto_enabled":true,"units_enabled":true}"#;
    for place in [".local/state/storage-daemon", "elsewhere"] {
        let (_temp, mut config) = fixture();
        let older = config.home.join(place);
        fs::create_dir_all(&older).unwrap();
        fs::write(older.join("policy.json"), armed).unwrap();
        fs::write(older.join("operation.lock"), "").unwrap();
        fs::set_permissions(&older, fs::Permissions::from_mode(0o755)).unwrap();
        config.state_directory = Some(older.clone());
        let refused = Storage::new(config).err().expect("it was taken");
        let said = format!("{refused:#}");
        assert!(said.contains("is not of this daemon"), "{said}");
        // As it was, and nothing beside it.
        assert_eq!(
            fs::read_to_string(older.join("policy.json")).unwrap(),
            armed
        );
        assert_eq!(fs::read_dir(&older).unwrap().count(), 2);
        let mode = fs::metadata(&older).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o755);
    }
}

#[test]
fn a_second_daemon_does_not_get_the_state_while_the_first_one_has_it() {
    let (_temp, config) = fixture();
    let first = Storage::new(config.clone()).unwrap();
    let second = Storage::new(config.clone()).err().unwrap();
    let said = format!("{second:#}");
    assert!(said.contains("Another storage daemon has"), "{said}");
    // Nothing that is saved takes the lock away, and no file there is one, whatever its name.
    state::save_policy(&config, &automatic());
    for name in ["operation.lock", "policy.json", "she3list-storage-format"] {
        let (path, new) = (
            state::directory(&config).join(name),
            config.home.join("new"),
        );
        let text = fs::read(&path).unwrap_or_default();
        fs::write(&new, text).unwrap();
        fs::rename(new, path).unwrap();
        assert!(Storage::new(config.clone()).is_err(), "{name}");
    }
    drop(first);
    // A program that another test starts has the lock too until it has become
    // that program.
    let free = (0..100).any(|_| {
        std::thread::sleep(Duration::from_millis(10));
        Storage::new(config.clone()).is_ok()
    });
    assert!(free);
}

// What the daemon does by itself.

#[tokio::test]
async fn it_measures_thoroughly_at_the_first_look_and_then_twelve_hours_later() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config.clone()).unwrap();
    storage.look(false);
    let work = storage.view().running.as_ref().map(|it| it.work);
    if let Some(work) = work {
        assert_eq!(work.doing, Doing::Inventory);
        assert_eq!(work.begun_by, BegunBy::Schedule);
    }
    let first = settled(&storage).await.inventory;
    assert!(first.is_some());
    let observed = storage.inventory().unwrap().observed.unwrap();
    assert!(observed.thorough);
    storage.look(true);
    assert_eq!(settled(&storage).await.inventory, first);
    // Another session does not measure again either.
    drop(storage);
    let due = |observed: Option<Observed>, begun: Option<u64>, at: u64| {
        let snapshot = Snapshot {
            observed,
            ..Default::default()
        };
        let mut view = super::View::read(&state::Owner::assumed(&config), at, true);
        view.snapshot = Some(Arc::new(snapshot));
        view.inventory_at = begun;
        view.inventory_due(at)
    };
    let at = observed.measured_at;
    assert!(!due(Some(observed.clone()), None, at + INVENTORY - 1));
    assert!(due(Some(observed.clone()), None, at + INVENTORY));
    // A quick one does not count, and neither does one from the time to come.
    let quick = Observed {
        thorough: false,
        ..observed.clone()
    };
    assert!(due(Some(quick), None, at));
    assert!(due(Some(observed), None, at - 60));
    // One that was begun here and came to nothing is not tried at every look.
    assert!(!due(None, Some(at), at + INVENTORY - 1));
    assert!(due(None, Some(at), at + INVENTORY));
}

#[tokio::test]
async fn it_cleans_by_itself_only_when_switched_on_and_not_at_the_first_look() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    storage.look(true);
    settled(&storage).await;
    // Off, and nothing is due but a cleanup.
    storage.look(true);
    settled(&storage).await;
    assert!(storage.history().is_empty() && artifact(&profile));
    storage.set_policy(automatic()).unwrap();
    storage.look(false);
    settled(&storage).await;
    assert!(storage.history().is_empty() && artifact(&profile));
    storage.look(true);
    let state = settled(&storage).await;
    assert_eq!(state.error, None);
    let run = &storage.history()[0];
    assert_eq!((run.trigger, run.removed), (Trigger::Housekeeping, 1));
    assert!(!artifact(&profile));
    // What is left was measured, and that is what callers see.
    assert_eq!(state.inventory, saved(&config).map(|it| it.revision));
    assert!(storage.inventory().unwrap().candidates.is_empty());
}

#[tokio::test]
async fn it_begins_nothing_for_an_hour_after_a_person_has_ended_what_it_began() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config).unwrap();
    occupy(&storage, Doing::Cleanup, BegunBy::Schedule);
    // Nothing else either, while that goes on.
    storage.look(true);
    assert!(storage.cancel());
    assert_eq!(settled(&storage).await.error, None);
    storage.look(true);
    assert!(storage.view().running.is_none());
    assert_eq!(storage.view().inventory_at, None);
    // A person may ask for anything meanwhile.
    storage.scan().unwrap();
    settled(&storage).await;
    storage.view().quiet_since = Some(now() - QUIET);
    storage.look(true);
    assert!(storage.view().inventory_at.is_some());
    settled(&storage).await;
}

#[tokio::test]
async fn the_hour_after_a_person_has_ended_something_goes_on_in_the_next_session() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    state::save_policy(&config, &automatic());
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    occupy(&storage, Doing::Cleanup, BegunBy::Schedule);
    assert!(storage.cancel());
    settled(&storage).await;
    let storage = next_daemon(storage, next_month).await;
    for _ in 0..3 {
        storage.look(true);
        settled(&storage).await;
    }
    assert!(artifact(&profile) && storage.history().is_empty());
    assert_eq!(storage.inventory(), None);
    // And it ends there.
    let storage = next_daemon(storage, || next_month() + QUIET).await;
    for _ in 0..2 {
        storage.look(true);
        settled(&storage).await;
    }
    assert!(!artifact(&profile));
}

#[test]
fn an_inventory_of_its_own_that_was_stopped_replaces_nothing() {
    let (_temp, config) = fixture();
    profile(&config);
    let shown = measured(&config, now());
    let storage = Storage::new(config.clone()).unwrap();
    let course = Course::default();
    course.cancel();
    let standing = storage.view().standing.clone();
    let stopped = storage.measure_thoroughly(&standing, &course);
    assert!(!matches!(stopped, Ok(Some(_))));
    assert_eq!(saved(&config).unwrap().revision, shown.revision);
}

#[tokio::test]
async fn it_keeps_looking_for_as_long_as_it_is_waited_for() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    state::save_policy(&config, &automatic());
    let storage = Storage::with_clock(config, next_month).unwrap();
    let pace = Pace {
        first: Duration::from_millis(1),
        between: Duration::from_millis(1),
    };
    let cleaned = async {
        while storage.history().is_empty() {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    let cleaned = tokio::time::timeout(Duration::from_secs(60), cleaned);
    tokio::select! {
        () = storage.keep(pace) => unreachable!(),
        cleaned = cleaned => cleaned.expect("nothing was cleaned"),
    }
    settled(&storage).await;
    assert!(!artifact(&profile));
}

#[tokio::test]
async fn what_has_had_its_time_is_ended_and_says_so() {
    let (_temp, config) = fixture();
    let limits = Limits {
        other: Duration::from_millis(20),
        grace: Duration::from_secs(60),
        ..Limits::default()
    };
    let (told, expired) = mpsc::channel();
    let expire = move || told.send(()).unwrap();
    let storage = Storage::with(config.clone(), now, limits, expire).unwrap();
    occupy(&storage, Doing::Inventory, BegunBy::Person);
    let state = settled(&storage).await;
    let expected = "Ended after 0 minutes, the most it may take";
    assert_eq!(state.error.as_deref(), Some(expected));
    assert_eq!(storage.view().quiet_since, None);
    // What the daemon had begun is not begun again at the next look.
    occupy(&storage, Doing::Cleanup, BegunBy::Schedule);
    assert_eq!(settled(&storage).await.error.as_deref(), Some(expected));
    assert!(state::load::<u64>(&config, Kept::Quiet).is_some());
    storage.look(true);
    assert!(storage.view().running.is_none());
    // The next one has its own time, and nobody waits for what has ended.
    assert!(expired.try_recv().is_err());
    storage.scan().unwrap();
    settled(&storage).await;
}

#[tokio::test]
async fn a_daemon_ends_when_a_step_does_not_whoever_holds_its_state_meanwhile() {
    let (_temp, config) = fixture();
    let limits = Limits {
        other: Duration::from_millis(20),
        grace: Duration::from_millis(50),
        ..Limits::default()
    };
    let (told, expired) = mpsc::channel();
    let expire = move || told.send(Instant::now()).unwrap();
    let storage = Storage::with(config.clone(), now, limits, expire).unwrap();
    let (release, held) = mpsc::channel::<()>();
    let work = Work {
        doing: Doing::Cleanup,
        begun_by: BegunBy::Schedule,
    };
    let begun = Instant::now();
    storage.begin(&mut storage.view(), work, move |_, _| {
        let _ = held.recv();
        Done::measured(None, Ok(None))
    });
    // Somebody waits for the disk with the state in their hands, for longer than that.
    let view = storage.view();
    let ended = expired.recv_timeout(Duration::from_secs(60));
    let took = ended.expect("the daemon goes on") - begun;
    assert!(took >= Duration::from_millis(70), "{took:?}");
    // Nobody lets go of the state before this: that it is told at all is the point.
    drop(view);
    // Nothing was written for that, and the next daemon still knows that it has to wait.
    assert!(state::load::<u64>(&config, Kept::Quiet).is_none());
    drop(release);
    settled(&storage).await;
}

// The end.

#[tokio::test]
async fn a_daemon_that_ends_stops_its_work_and_begins_nothing_more() {
    let (_temp, config) = fixture();
    let shown = measured(&config, now());
    let storage = Storage::new(config).unwrap();
    occupy(&storage, Doing::Cleanup, BegunBy::Person);
    storage.end();
    settled(&storage).await;
    assert_eq!(storage.scan(), Err(Refused::NotDone(NotDone::Stopping)));
    assert_eq!(
        storage.clean(CleanParams::all(shown.revision)),
        Err(Refused::NotDone(NotDone::Stopping))
    );
    assert_eq!(
        storage.set_policy(automatic()),
        Err(Refused::NotDone(NotDone::Stopping))
    );
    storage.look(true);
    assert!(storage.view().running.is_none());
    assert_eq!(storage.view().inventory_at, None);
}

#[tokio::test]
async fn a_cleanup_that_the_end_has_stopped_is_the_last_one() {
    for (doing, cleans) in [(Doing::Cleanup, false), (Doing::Inventory, true)] {
        let (_temp, config) = fixture();
        let profile = profile(&config);
        measured(&config, next_month());
        let storage = Storage::with_clock(config.clone(), next_month).unwrap();
        let armed = Policy {
            shutdown_enabled: true,
            ..Policy::default()
        };
        storage.set_policy(armed).unwrap();
        occupy(&storage, doing, BegunBy::Person);
        // Twice, as the daemon does it.
        storage.end();
        storage.end();
        settled(&storage).await;
        storage.end();
        storage.clean_at_the_end();
        assert_eq!(!artifact(&profile), cleans, "{doing:?}");
        assert_eq!(state::history(&config).len(), usize::from(cleans));
    }
}

#[test]
fn the_end_of_the_session_cleans_only_when_switched_on() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    measured(&config, next_month());
    let storage = Storage::with_clock(config, next_month).unwrap();
    storage.clean_at_the_end();
    assert!(artifact(&profile));
    let armed = Policy {
        shutdown_enabled: true,
        ..Policy::default()
    };
    storage.set_policy(armed).unwrap();
    storage.clean_at_the_end();
    assert!(!artifact(&profile));
    let recorded = state::history(storage.config());
    assert_eq!(recorded.len(), 1);
    assert_eq!(
        (recorded[0].trigger, recorded[0].removed),
        (Trigger::Shutdown, 1)
    );
}

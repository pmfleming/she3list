// What the daemon may do unasked only when everything that permits it is certain, and what
// it says when it is not.
use super::tests::{
    artifact, automatic, fixture, measured, next_daemon, next_month, occupy, profile, settled,
};
use super::{Course, Storage};
use crate::{
    model::{Config, Kind, Policy, Snapshot, now},
    state::{Kept, made as state},
};
use shelllist_daemon_core::{
    field_name,
    socket::{Refused, Rule},
};
use std::{fs, path::Path, sync::Arc};
use storage_api::{
    model::{BegunBy, Doing},
    params::CleanParams,
    refusals::NotCleaned,
};

fn armed() -> Policy {
    Policy {
        shutdown_enabled: true,
        ..automatic()
    }
}
struct Faulty;
impl Faulty {
    fn full(names: &[&'static str]) -> Self {
        state::FULL.with_borrow_mut(|full| *full = names.to_vec());
        Self
    }
    fn unconfirmed(names: &[&'static str]) -> Self {
        state::UNCONFIRMED.with_borrow_mut(|it| *it = names.to_vec());
        Self
    }
}
impl Drop for Faulty {
    fn drop(&mut self) {
        state::FULL.with_borrow_mut(Vec::clear);
        state::UNCONFIRMED.with_borrow_mut(Vec::clear);
    }
}
// Nothing is removed by this daemon unasked, now and at its end, and it says why.
async fn does_nothing_unasked(storage: &Arc<Storage>, cache: &Path) {
    let state = storage.state();
    assert!(state.switched_off.is_some(), "{state:?}");
    assert!(!state.policy.shutdown_enabled && !state.policy.auto_enabled);
    assert_eq!(state.at_shutdown, None);
    for _ in 0..3 {
        storage.look(true);
        settled(storage).await;
    }
    storage.clean_at_the_end();
    assert!(artifact(cache) && storage.history().is_empty());
}

#[tokio::test]
async fn a_policy_that_the_disk_did_not_confirm_switches_everything_off_until_it_is_saved() {
    for policy in [armed(), Policy::default()] {
        let (_temp, config) = fixture();
        let profile = profile(&config);
        measured(&config, next_month());
        // One way the old policy permits nothing, and the other way it permits everything.
        if policy == Policy::default() {
            state::save_policy(&config, &armed());
        }
        let storage = Storage::with_clock(config.clone(), next_month).unwrap();
        let refused = {
            let _faulty = Faulty::unconfirmed(&["policy.json"]);
            storage.set_policy(policy.clone())
        };
        assert!(matches!(refused, Err(Refused::Failed { .. })));
        does_nothing_unasked(&storage, &profile).await;
        // Another daemon finds the new policy in the file, and knows that nobody was told so.
        let storage = next_daemon(storage, next_month).await;
        does_nothing_unasked(&storage, &profile).await;
        // A person says it again, and it is the same.
        assert_eq!(storage.set_policy(armed()), Ok(armed()));
        let state = storage.state();
        assert_eq!((state.policy, state.switched_off), (armed(), None));
        storage.clean_at_the_end();
        assert!(!artifact(&profile));
    }
}

#[tokio::test]
async fn a_policy_that_cannot_even_be_begun_switches_this_session_off() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    measured(&config, next_month());
    state::save_policy(&config, &armed());
    let storage = Storage::with_clock(config, next_month).unwrap();
    let refused = {
        let _faulty = Faulty::full(&["policy.in-doubt"]);
        storage.set_policy(Policy::default())
    };
    assert!(matches!(refused, Err(Refused::Failed { .. })));
    does_nothing_unasked(&storage, &profile).await;
}

#[tokio::test]
async fn a_state_that_does_not_say_clearly_what_it_is_permits_nothing() {
    const MARK: &str = "she3list-storage-format";
    type Change = fn(&Path);
    let changes: [(&str, Change); 4] = [
        ("an empty mark", |folder| {
            fs::write(folder.join(MARK), "").unwrap()
        }),
        ("a mark of anything", |folder| {
            fs::write(folder.join(MARK), "garbage").unwrap()
        }),
        ("a mark that is no file", |folder| {
            fs::remove_file(folder.join(MARK)).unwrap();
            std::os::unix::fs::symlink("elsewhere", folder.join(MARK)).unwrap();
        }),
        ("another mark beside it", |folder| {
            fs::write(folder.join("generation-2"), "").unwrap()
        }),
    ];
    for (case, change) in changes {
        let (_temp, config) = fixture();
        let profile = profile(&config);
        measured(&config, next_month());
        state::save_policy(&config, &armed());
        let folder = state::directory(&config);
        change(&folder);
        for _ in 0..2 {
            let storage = Storage::with_clock(config.clone(), next_month).unwrap();
            println!("{case}");
            does_nothing_unasked(&storage, &profile).await;
            let config = config.clone();
            drop(next_daemon(storage, next_month).await);
            // Nobody else has it when the next one starts.
            while Storage::new(config.clone()).is_err() {}
        }
        // A person decides, and it holds for the next daemon too.
        let storage = Storage::with_clock(config.clone(), next_month).unwrap();
        storage.set_policy(armed()).unwrap();
        let storage = next_daemon(storage, next_month).await;
        assert_eq!(storage.state().switched_off, None, "{case}");
        storage.clean_at_the_end();
        assert!(!artifact(&profile), "{case}");
    }
}

#[test]
fn a_state_of_another_version_is_neither_read_nor_changed() {
    let (_temp, config) = fixture();
    state::save_policy(&config, &armed());
    let mark = state::directory(&config).join("she3list-storage-format");
    assert_eq!(fs::read_to_string(&mark).unwrap(), "she3list-storage 3\n");
    fs::write(&mark, "she3list-storage 4\n").unwrap();
    let policy = fs::read(state::file(&config, Kept::Policy)).unwrap();
    let refused = Storage::new(config.clone()).err().expect("it was taken");
    assert!(format!("{refused:#}").contains("another version"));
    assert_eq!(fs::read_to_string(&mark).unwrap(), "she3list-storage 4\n");
    assert_eq!(
        fs::read(state::file(&config, Kept::Policy)).unwrap(),
        policy
    );
}

#[tokio::test]
async fn an_hour_of_quiet_that_cannot_be_written_or_read_is_still_one() {
    for (case, unreadable) in [("not written", false), ("not read", true)] {
        let (_temp, config) = fixture();
        let profile = profile(&config);
        state::save_policy(&config, &automatic());
        let storage = Storage::with_clock(config.clone(), next_month).unwrap();
        occupy(&storage, Doing::Cleanup, BegunBy::Schedule);
        if unreadable {
            assert!(storage.cancel());
            settled(&storage).await;
            fs::write(state::file(&config, Kept::Quiet), "{").unwrap();
        } else {
            // No room for it from now on, on whatever thread it is written.
            fs::create_dir(state::file(&config, Kept::Quiet)).unwrap();
            assert!(storage.cancel());
            settled(&storage).await;
        }
        let storage = next_daemon(storage, next_month).await;
        for _ in 0..3 {
            storage.look(true);
            settled(&storage).await;
        }
        assert!(artifact(&profile), "{case}");
        assert!(storage.history().is_empty() && storage.inventory().is_none());
    }
}

#[tokio::test]
async fn a_daemon_that_died_with_something_of_its_own_under_way_is_followed_by_a_quiet_one() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    state::save_policy(&config, &automatic());
    let begun = state::directory(&config).join("begun");
    // It is there for as long as that goes on, and no longer.
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    occupy(&storage, Doing::Inventory, BegunBy::Schedule);
    assert!(begun.exists());
    storage.end();
    settled(&storage).await;
    assert!(!begun.exists());
    let _ = next_daemon(storage, next_month).await;
    // Here it is left over.
    fs::write(&begun, "").unwrap();
    let mut storage = None;
    while storage.is_none() {
        storage = Storage::with_clock(config.clone(), next_month).ok();
    }
    let storage = storage.unwrap();
    for _ in 0..3 {
        storage.look(true);
        settled(&storage).await;
    }
    assert!(artifact(&profile) && storage.inventory().is_none());
    assert!(!begun.exists());
}

#[tokio::test]
async fn what_cannot_be_marked_as_begun_is_not_begun() {
    let (_temp, config) = fixture();
    let storage = Storage::new(config).unwrap();
    {
        let _faulty = Faulty::full(&["begun"]);
        storage.look(true);
        assert!(storage.view().running.is_none());
        assert_eq!(storage.view().inventory_at, None);
    }
    storage.look(true);
    settled(&storage).await;
    assert!(storage.inventory().is_some());
}

#[tokio::test]
async fn a_preview_does_not_come_back_with_the_policy_it_was_made_under() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    let shown = measured(&config, next_month());
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    let other = Policy {
        retention_days: 300,
        ..Policy::default()
    };
    {
        // There is no room for the plans, and there is for the policies.
        let _faulty = Faulty::full(&["snapshot.json"]);
        storage.set_policy(other).unwrap();
        storage.set_policy(Policy::default()).unwrap();
    }
    assert_eq!(state::snapshot(&config).unwrap().policy, Policy::default());
    let refused = storage.clean(CleanParams::all(shown.revision));
    assert_eq!(refused, Err(Refused::Said(NotCleaned::PreviewChanged)));
    settled(&storage).await;
    assert!(artifact(&profile));
}

#[tokio::test]
async fn it_is_too_late_to_cancel_once_the_inventory_is_being_saved() {
    let (_temp, config) = fixture();
    profile(&config);
    let storage = Storage::new(config.clone()).unwrap();
    let standing = storage.view().standing.clone();
    // As the work does it, with somebody who cancels after every step of it.
    let course = Course::default();
    let snapshot = storage.measure(&standing, &course).unwrap();
    assert!(snapshot.complete);
    assert!(!course.cancel(), "it said that it was ended");
    // In time it is, and the inventory says so, whatever it had measured by then.
    let course = Course::default();
    assert!(course.cancel());
    let snapshot = storage.measure(&standing, &course).unwrap();
    assert!(!snapshot.complete);
    // Over the socket: whatever the answer is, the inventory says the same.
    for wait in 0..30 {
        storage.scan().unwrap();
        std::thread::sleep(std::time::Duration::from_micros(wait * 200));
        let cancelled = storage.cancel();
        settled(&storage).await;
        let inventory = storage.inventory().unwrap();
        assert_eq!(inventory.complete, !cancelled, "after {wait}");
    }
}

#[tokio::test]
async fn a_pin_that_is_a_link_is_kept_as_what_it_leads_to() {
    let (_temp, config) = fixture();
    let profile = profile(&config);
    let (link, lost) = (config.home.join("link"), config.home.join("lost"));
    let project = config.workspace_roots[0].join("p");
    std::os::unix::fs::symlink(&project, &link).unwrap();
    std::os::unix::fs::symlink("nowhere", &lost).unwrap();
    let pinned = |path: &Path| Policy {
        excluded_projects: vec![path.into()],
        ..armed()
    };
    let storage = Storage::with_clock(config.clone(), next_month).unwrap();
    assert_eq!(storage.set_policy(pinned(&link)), Ok(pinned(&project)));
    // What does not exist yet is kept as it is written, behind what does.
    let later = storage.set_policy(pinned(&link.join("not/yet")));
    assert_eq!(later, Ok(pinned(&project.join("not/yet"))));
    let (field, rule) = (field_name!("excluded_projects"), Rule::Form);
    let refused = storage.set_policy(pinned(&lost));
    assert_eq!(refused, Err(Refused::Invalid { field, rule }));
    storage.set_policy(pinned(&link)).unwrap();
    for _ in 0..3 {
        storage.look(true);
        settled(&storage).await;
    }
    storage.clean_at_the_end();
    assert!(artifact(&profile));
}

#[test]
fn a_place_where_only_a_person_removes_is_in_no_place_where_the_daemon_does() {
    let (_temp, config) = fixture();
    let name = format!("claude-{}", rustix::process::getuid().as_raw());
    let linked = config.home.join("linked");
    std::os::unix::fs::symlink(&config.workspace_roots[0], &linked).unwrap();
    let scratch = |place: &str| Config {
        agent_scratch: Some(config.home.join(place).join(&name)),
        ..config.clone()
    };
    assert!(scratch("elsewhere").validate().is_ok());
    for place in [
        "Projects",
        "Projects/p/t",
        "linked",
        ".gradle/caches",
        ".cargo",
    ] {
        let said = scratch(place).validate().unwrap_err().to_string();
        assert!(said.contains("overlap"), "{place}: {said}");
        assert!(Storage::new(scratch(place)).is_err(), "{place}");
    }
    // The other way round, and the state among what is cleaned.
    let within = Config {
        workspace_roots: vec![config.home.join("elsewhere").join(&name).join("work")],
        ..scratch("elsewhere")
    };
    assert!(within.validate().is_err());
    let state = Config {
        state_directory: Some(config.home.join("Projects/state")),
        ..config.clone()
    };
    assert!(state.validate().is_err());
}

#[test]
fn an_inventory_that_is_too_large_for_its_file_leaves_the_last_one() {
    let (_temp, config) = fixture();
    let shown = measured(&config, now());
    let path = config.home.join("x".repeat(4000));
    let candidate = crate::model::Candidate::of(&path, &path, Kind::Node);
    let mut large = Snapshot {
        candidates: vec![candidate; 2200],
        ..Snapshot::default()
    };
    let holder = state::Owner::assumed(&config);
    let refused = crate::state::save_snapshot(&holder, &mut large, 0).unwrap_err();
    assert!(refused.to_string().contains("exceeds limit"), "{refused}");
    assert_eq!(state::snapshot(&config).unwrap().revision, shown.revision);
}

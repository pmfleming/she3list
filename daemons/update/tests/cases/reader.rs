//! What the worker reads for the program that started it, through a real process.
use super::update::begin;
use crate::common::{Fixture, wait_for};
use shelllist_daemon_core::{
    BlockingCaller,
    blocking_caller::NoAnswer,
    socket::{OPENING_BYTES, Refused, Rule},
};
use std::{
    io::{Read, Write},
    os::{
        fd::OwnedFd,
        unix::{fs::PermissionsExt as _, net::UnixStream},
    },
    process::{Child, Stdio},
    time::Duration,
};
use update_api::{
    UpdateReader,
    generations::Page,
    params::{Action, GenerationParams, GenerationsParams, PolicyParams},
    reader,
    refusals::{NoGenerations, NotStarted, WhyNot},
};

const PATIENCE: Duration = Duration::from_secs(20);

fn start(f: &Fixture) -> (UnixStream, Child) {
    let (ours, theirs) = UnixStream::pair().unwrap();
    let mut command = f.worker("read");
    command.stdin(Stdio::from(OwnedFd::from(theirs)));
    (ours, command.spawn().unwrap())
}

#[tokio::test]
async fn one_connection_reads_everything_and_its_end_is_the_end_of_the_worker() {
    let f = Fixture::system().await;
    let (stream, mut child) = start(&f);
    let mut reader = BlockingCaller::over(UpdateReader, stream, PATIENCE).unwrap();
    let report = reader.call::<reader::Report>(&(), PATIENCE).unwrap();
    assert_eq!(
        report.system.active.as_deref(),
        f.profile("original").to_str()
    );
    assert_eq!(report.baseline.valid, Some(true), "{:?}", report.baseline);
    let software = reader.call::<reader::Software>(&(), PATIENCE).unwrap();
    assert_eq!(software.tools.len(), report.tools.len());
    let nobody = PolicyParams {
        package: "nobody".into(),
        store_path: None,
    };
    let policy = reader.call::<reader::Policy>(&nobody, PATIENCE).unwrap();
    assert_eq!(policy, None);
    let all = GenerationsParams {
        page: Page::System,
        query: String::new(),
        offset: 0,
        revision: None,
    };
    let list = reader.call::<reader::List>(&all, PATIENCE).unwrap();
    assert!(list.next_update.is_some());
    let long = GenerationsParams {
        query: "x".repeat(201),
        ..all
    };
    let refused = reader.call::<reader::List>(&long, PATIENCE).unwrap_err();
    let NoAnswer::Refused(Refused::Invalid { field, rule }) = refused else {
        panic!("{refused:?}");
    };
    assert_eq!(field.as_str(), "query");
    assert!(matches!(rule, Rule::Length { most: 200, .. }), "{rule:?}");
    let missing = GenerationParams {
        generation: 77,
        page: Page::System,
        query: String::new(),
        offset: 0,
        revision: None,
    };
    let refused = reader.call::<reader::Page>(&missing, PATIENCE).unwrap_err();
    let not_kept = NoAnswer::Refused(Refused::Said(NoGenerations::NotKept));
    assert_eq!(refused, not_kept);
    drop(reader);
    assert!(child.wait().unwrap().success());
}

/// Another build, or something else altogether: the worker answers nothing and ends.
#[test]
fn a_caller_that_does_not_say_who_it_is_gets_no_answer() {
    let f = Fixture::new();
    let (mut stream, mut child) = start(&f);
    stream.write_all(&[b'{'; 200]).unwrap();
    stream.set_read_timeout(Some(PATIENCE)).unwrap();
    let mut said = Vec::new();
    // With what was not read yet the end can be an error too.
    let _ = stream.read_to_end(&mut said);
    assert!(said.len() <= OPENING_BYTES, "{said:?}");
    child.wait().unwrap();
}

/// The daemon leaves when it has waited long enough. What the worker has started for it may
/// not go on alone.
#[tokio::test]
async fn a_caller_that_leaves_ends_what_was_started_for_it() {
    let f = Fixture::system().await;
    f.effect("git", "descendants");
    let (stream, mut child) = start(&f);
    let mut reader = BlockingCaller::over(UpdateReader, stream, PATIENCE).unwrap();
    let late = reader.call::<reader::Report>(&(), Duration::from_millis(1500));
    assert_eq!(late.unwrap_err(), NoAnswer::Late);
    wait_for(&f.root().join("started")).await;
    drop(reader);
    child.wait().unwrap();
    f.mark("allow-effect");
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!f.root().join("escaped").exists());
}

/// Who cannot ask root asks here before the computer is started again, and hears the same.
#[tokio::test]
async fn a_restart_is_refused_while_an_installation_runs_or_was_cut_short() {
    let f = Fixture::system().await;
    let may = || {
        let (stream, _child) = start(&f);
        let mut reader = BlockingCaller::over(UpdateReader, stream, PATIENCE).unwrap();
        reader.call::<reader::MayRestart>(&(), PATIENCE)
    };
    let refused = |why| Err(NoAnswer::Refused(Refused::Said(why)));
    may().unwrap();
    let held = update_worker::fs::lock(&f.config.deployment_lock, false);
    let held = held.unwrap().unwrap();
    assert_eq!(may(), refused(NotStarted::Running));
    drop(held);
    for journal in ["transaction.json", "rollback.json"] {
        let journal = f.config.state_directory.join(journal);
        std::fs::write(&journal, "{}").unwrap();
        let why = NotStarted::Blocked(WhyNot::NeedsRecovery);
        assert_eq!(may(), refused(why));
        let report = update_worker::status::report(&f.config).await.unwrap();
        assert!(report.system.pending_transaction, "{}", journal.display());
        std::fs::remove_file(journal).unwrap();
    }
    may().unwrap();
    let profile = &f.config.system_profile;
    std::fs::remove_file(profile).unwrap();
    std::os::unix::fs::symlink(f.profile("candidate"), profile).unwrap();
    let why = NotStarted::Blocked(WhyNot::OtherNextBoot);
    assert_eq!(may(), refused(why));
}

/// Nobody can say whether an installation was cut short. Then it counts as one that was: the
/// computer is not restarted into it, and who looks is told.
#[tokio::test]
async fn what_cannot_be_read_of_an_earlier_installation_counts_as_cut_short() {
    let f = Fixture::system().await;
    let state = &f.config.state_directory;
    let mode = |mode| {
        let mode = std::fs::Permissions::from_mode(mode);
        std::fs::set_permissions(state, mode).unwrap();
    };
    mode(0o000);
    if state.join("transaction.json").try_exists().is_ok() {
        // Root reads everything.
        return;
    }
    let (stream, _child) = start(&f);
    let mut reader = BlockingCaller::over(UpdateReader, stream, PATIENCE).unwrap();
    let may = reader.call::<reader::MayRestart>(&(), PATIENCE);
    let report = reader.call::<reader::Report>(&(), PATIENCE);
    let blocked = update_worker::update::refusal(&f.config).map(drop);
    let recover = begin(&f, Action::Recover).await;
    mode(0o700);
    let why = NotStarted::Blocked(WhyNot::NeedsRecovery);
    assert_eq!(may, Err(NoAnswer::Refused(Refused::Said(why))));
    assert_eq!(recover, Err(Refused::Said(why)));
    let system = report.unwrap().system;
    assert!(system.pending_transaction, "{system:?}");
    assert_eq!(system.staged_for_next_boot, None);
    let said = system.errors.join("\n");
    assert!(said.contains("needs recovery cannot be read"), "{said}");
    assert!(said.contains("Permission denied"), "{said}");
    assert_eq!(blocked.unwrap_err().why, WhyNot::NeedsRecovery);
}

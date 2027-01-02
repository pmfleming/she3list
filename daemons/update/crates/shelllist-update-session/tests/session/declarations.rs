//! Every method and every stream of the declaration, against the real daemon, and every word
//! that it refuses with and root has no part in. Those of root are in `root.rs`.
use std::{fs, time::Duration};

use anyhow::Result;
use shelllist_daemon_core::{
    api::Call,
    field_name,
    socket::{Answer, Refused, Rule},
};
use update_api::{
    examples,
    generations::Page,
    overview::Reported,
    params::{HistoryParams, LogParams, OpenParams},
    refusals::{NoGenerations, NoHistory, NoLog, NoPolicy, NoWorker, NotSaved, NotStarted},
    runs::{JobState, Lane, Phase},
    session::{
        Changed, Generation, Generations, History, Log, Method, Open, Overview, PackagePolicyOf,
        Refresh, RunAction, SetBuilds, SetPackagePolicy, Software, Stream,
    },
};

use super::support::{Session, executable, no, until};

#[tokio::test]
async fn every_declared_method_and_stream_reaches_its_typed_handler() -> Result<()> {
    let (mut session, run) = Session::start_after(Phase::Staged, 0).await?;
    executable(
        &session.place.path("bin/shelllist"),
        "echo \"$* $XDG_ACTIVATION_TOKEN\" >> \"$HOME/opened\"\n",
    )?;
    let mut peer = session.peer().await?;
    let mut served = Vec::new();
    macro_rules! ask {
        ($method:ident, $params:expr) => {{
            served.push($method::NAME);
            peer.call::<$method>(&$params).await?
        }};
    }
    let state = ask!(Refresh, ()).map_err(no)?;
    assert!(state.available && state.error.is_none());
    assert_eq!(state.jobs.len(), 1);
    assert_eq!(
        (state.jobs[0].lane, state.jobs[0].status),
        (Lane::System, JobState::Completed)
    );
    let overview = ask!(Overview, ()).map_err(no)?;
    // The one thing in which the played worker is another one: nothing was cut short.
    let mut report = examples::report();
    report.system.pending_transaction = false;
    assert_eq!(overview.report, Reported::Known(Box::new(report)));
    assert!(overview.history_available && overview.issues.is_empty());
    let page = ask!(History, HistoryParams::default()).map_err(no)?;
    assert_eq!(page.entries[0].record.job.id, run);
    // There is no `journalctl` among the programs of this test.
    let log = ask!(Log, LogParams { run_id: run });
    assert!(matches!(log, Err(Refused::Failed { .. })), "{log:?}");
    let list = ask!(Generations, Generations::example()).map_err(no)?;
    assert_eq!(list, examples::generations());
    for page in Page::ALL {
        let one = ask!(Generation, examples::generation_params(*page)).map_err(no)?;
        assert_eq!(one, examples::generation_page(*page));
    }
    let policy = ask!(PackagePolicyOf, PackagePolicyOf::example()).map_err(no)?;
    assert_eq!(policy, Some(examples::package_policy()));
    let software = ask!(Software, ()).map_err(no)?;
    assert_eq!(software, examples::software());
    for params in [Open::example(), OpenParams::default()] {
        ask!(Open, params).map_err(no)?;
    }
    let opened = fs::read_to_string(session.place.path("home/opened"))?;
    assert_eq!(opened, "updates run run-1 token\nupdates next \n");
    // Root has no sockets here, or not for this process. Nothing is asked of a real one: on
    // a computer with this service both examples are refused, as they name no such plan.
    served.extend([RunAction::NAME, SetBuilds::NAME, SetPackagePolicy::NAME]);
    let mut watching = peer.watch::<Changed>(&()).await?;
    assert_eq!(watching.state().await?.jobs, state.jobs);
    served.sort_unstable();
    served.dedup();
    let mut declared: Vec<_> = Method::ALL.iter().map(|it| it.name()).collect();
    declared.sort_unstable();
    assert_eq!(served, declared);
    assert_eq!(Stream::ALL.len(), 1);
    session.shutdown().await
}

fn said<T, E>(answer: Answer<T, E>) -> Option<E> {
    match answer {
        Err(Refused::Said(why)) => Some(why),
        _ => None,
    }
}

#[tokio::test]
async fn what_the_history_refuses_is_said_in_its_words() -> Result<()> {
    let mut session = Session::start().await?;
    let mut peer = session.peer().await?;
    let old = HistoryParams {
        cursor: Some(format!("{}:0", "0".repeat(32))),
        ..HistoryParams::default()
    };
    let refused = peer.call::<History>(&old).await?;
    assert_eq!(said(refused), Some(NoHistory::Changed));
    let many = HistoryParams {
        limit: Some(101),
        ..HistoryParams::default()
    };
    let refused = peer.call::<History>(&many).await?;
    let (field, rule) = (
        field_name!("limit"),
        Rule::Range {
            least: 1,
            most: 100,
        },
    );
    assert_eq!(refused, Err(Refused::Invalid { field, rule }));
    let gone = |id: &str| LogParams { run_id: id.into() };
    let refused = peer.call::<Log>(&gone("run-of-another-year")).await?;
    assert_eq!(said(refused), Some(NoLog::NotKept));
    let form = || Refused::Invalid {
        field: field_name!("run_id"),
        rule: Rule::Form,
    };
    let refused = peer.call::<Log>(&gone("../../etc/shadow")).await?;
    assert_eq!(refused, Err(form()));
    let wrong = OpenParams {
        run_id: Some("--help".into()),
        activation_token: None,
    };
    let refused = peer.call::<Open>(&wrong).await?;
    assert_eq!(refused, Err(form_of_nothing(form)));
    session.shutdown().await
}

/// The same refusal for a method that has no words of its own.
fn form_of_nothing(
    form: impl Fn() -> Refused<NoLog>,
) -> Refused<shelllist_daemon_core::socket::Never> {
    match form() {
        Refused::Invalid { field, rule } => Refused::Invalid { field, rule },
        _ => unreachable!(),
    }
}

#[tokio::test]
async fn a_journal_that_says_nothing_and_a_log_that_is_gone_are_unreadable() -> Result<()> {
    let (mut session, run) = Session::start_after(Phase::Current, 0).await?;
    let journal = session.place.path("bin/journalctl");
    let mut peer = session.peer().await?;
    executable(&journal, "echo \"said: $*\"\n")?;
    let params = LogParams { run_id: run };
    let log = peer.call::<Log>(&params).await?.map_err(no)?;
    assert!(!log.truncated && log.run_id == params.run_id);
    assert!(
        log.text.contains(&format!("_PID={}", std::process::id())),
        "{}",
        log.text
    );
    executable(&journal, "printf '%040000d' 0\n")?;
    let log = peer.call::<Log>(&params).await?.map_err(no)?;
    assert!(log.truncated && log.text.len() == 32 * 1024);
    executable(&journal, "exit 1\n")?;
    let refused = peer.call::<Log>(&params).await?;
    assert_eq!(said(refused), Some(NoLog::Unreadable));
    session.shutdown().await
}

#[tokio::test]
async fn what_the_worker_refuses_or_does_not_do_is_said_in_words() -> Result<()> {
    let mut session = Session::start().await?;
    let mut peer = session.peer().await?;
    let (list, page) = (Generations::example(), Generation::example());
    let package = PackagePolicyOf::example();
    session.place.order("refuse")?;
    let refused = peer.call::<Generations>(&list).await?;
    assert_eq!(said(refused), Some(NoGenerations::Changed));
    let refused = peer.call::<Generation>(&page).await?;
    assert_eq!(said(refused), Some(NoGenerations::NotKept));
    let refused = peer.call::<PackagePolicyOf>(&package).await?;
    assert_eq!(said(refused), Some(NoPolicy::NotInstalled));
    session.place.order("invalid")?;
    let refused = peer.call::<Generations>(&list).await?;
    assert!(matches!(refused, Err(Refused::Invalid { .. })));
    for (order, why) in [
        ("other build", NoWorker::OtherBuild),
        ("end", NoWorker::Silent),
    ] {
        session.place.order(order)?;
        let refused = peer.call::<Generation>(&page).await?;
        assert_eq!(said(refused), Some(NoGenerations::Worker(why)));
        let refused = peer.call::<PackagePolicyOf>(&package).await?;
        assert_eq!(said(refused), Some(NoPolicy::Worker(why)));
        let refused = peer.call::<Software>(&()).await?;
        assert_eq!(said(refused), Some(why));
    }
    fs::remove_file(session.place.worker())?;
    let refused = peer.call::<Software>(&()).await?;
    assert_eq!(said(refused), Some(NoWorker::NotReached));
    session.shutdown().await
}

/// The rest of the overview does not wait for a worker that hangs, and the worker does not
/// stay.
#[tokio::test]
async fn a_worker_that_hangs_leaves_the_rest_of_the_overview_and_is_stopped() -> Result<()> {
    let (mut session, failed) = Session::start_after(Phase::Building, 1).await?;
    session.place.order("silent")?;
    let mut peer = session.peer().await?;
    // Two who ask at one time have one worker between them.
    let mut first = peer.ask::<Overview>(&()).await?;
    let mut second = peer.ask::<Overview>(&()).await?;
    for asked in [&mut first, &mut second] {
        let overview = asked.answer().await?.map_err(no)?;
        let Reported::Unknown { why } = &overview.report else {
            panic!("{overview:?}");
        };
        assert!(why.contains("in time"), "{why}");
        assert_eq!(overview.issue_total, 1, "{overview:?}");
        assert_eq!(overview.issues[0].run_id, failed);
    }
    let started = session.place.started();
    assert_eq!(started.len(), 1);
    let gone = || started.iter().all(|it| !alive(*it));
    until("the end of the worker", gone).await?;
    // A caller that leaves does not leave its worker behind either.
    peer.ask::<Generations>(&Generations::example()).await?;
    until("the worker", || session.place.started().len() == 2).await?;
    drop(peer);
    let last = session.place.started()[1];
    until("the end of the worker", || !alive(last)).await?;
    // When there is a worker again, the overview is whole again.
    session.place.order("")?;
    tokio::time::sleep(Duration::from_millis(2100)).await;
    let mut peer = session.peer().await?;
    let overview = peer.call::<Overview>(&()).await?.map_err(no)?;
    assert!(matches!(overview.report, Reported::Known(_)));
    session.shutdown().await
}

pub fn alive(process: i32) -> bool {
    fs::read_to_string(format!("/proc/{process}/stat")).is_ok_and(|it| {
        it.rsplit_once(')')
            .is_some_and(|(_, it)| !it.starts_with(" Z"))
    })
}

/// These have no meaning of their own here. They are what `root.rs` brings about.
#[expect(
    dead_code,
    reason = "the words of root are named here so that none is forgotten"
)]
const fn every_word_of_root(saved: NotSaved, started: NotStarted) {
    match saved {
        NotSaved::Deploying
        | NotSaved::Busy
        | NotSaved::Changed
        | NotSaved::NotConfigured
        | NotSaved::SourceNotAllowed
        | NotSaved::NoSuchRelease
        | NotSaved::NothingInstalled
        | NotSaved::BuildRuns
        | NotSaved::NotStopped
        | NotSaved::NotYours
        | NotSaved::Worker(_) => {}
    }
    match started {
        NotStarted::Running
        | NotStarted::Blocked(_)
        | NotStarted::Changed
        | NotStarted::NothingToRecover
        | NotStarted::RebootNotNeeded
        | NotStarted::NotTaken
        | NotStarted::NotYours
        | NotStarted::BatteryLow
        | NotStarted::NotOnMains { .. }
        | NotStarted::Worker(_) => {}
    }
}

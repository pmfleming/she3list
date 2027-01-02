//! Searches for devices.
use bt_api::{
    bluetooth::{GetRequests, Power, ScanProgress, Scans, StartScan, StopScan},
    params::{self, SetPowered},
    refusals::{Fault, NoRequest, NoScan, Trouble},
    requests::{Scan, ScanState},
};
use shelllist_daemon_core::{
    field_name,
    socket::{Ended, NotDone, Refused, Rule},
};

use super::{ATTIC, Caller, Program, STUDY, Story, adapter, answer, ask, bluez, enters};

const NOT_KNOWN: Refused<NoRequest> = Refused::Said(NoRequest::NotKnown);

fn search(adapter: Option<&str>, timeout_ms: u64) -> params::StartScan {
    params::StartScan {
        adapter_key: adapter.map(Into::into),
        timeout_ms,
    }
}

fn that(scan: &Scan) -> params::StopScan {
    params::StopScan {
        request_id: Some(scan.request_id.clone()),
    }
}

/// As everybody sees it.
fn seen(scan: &Scan, state: ScanState) -> Scan {
    Scan {
        state,
        snapshot: None,
        ..scan.clone()
    }
}

#[tokio::test]
async fn a_search_finds_devices_until_it_is_stopped() {
    let mut story = Story::begins().await;
    let mut other = story.other().await;
    let mut everybody = other.watch::<Scans>(&()).await.unwrap();
    assert!(everybody.state().await.unwrap().is_empty());

    let all = params::StartScan::default();
    let mut asked = story.caller.ask::<StartScan>(&all).await.unwrap();
    let scan = asked.answer().await.unwrap().unwrap();
    assert_eq!((&scan.adapter_key, scan.timeout_ms), (&None, 15_000));
    assert_eq!(scan.state, ScanState::Searching);
    assert!(adapter(scan.snapshot.as_ref().unwrap(), STUDY).discovering);
    let mut told = asked.then();
    assert_eq!(told.state().await.unwrap(), scan);
    let listed = [seen(&scan, ScanState::Searching)];
    everybody.until(|it| *it == listed).await.unwrap();
    let requests = ask::<GetRequests>(&mut story.caller, &()).await;
    assert_eq!(requests.scans, listed);
    story.hears("03").await;

    // Only whoever began it can follow it or stop it.
    let foreign = answer::<StopScan>(&mut other, &that(&scan)).await;
    assert_eq!(foreign.unwrap_err(), NOT_KNOWN);
    let mut foreign = other.watch::<ScanProgress>(&scan.request_id).await.unwrap();
    assert_eq!(foreign.end().await.unwrap(), Ended::Refused(NOT_KNOWN));

    let everything = params::StopScan::default();
    let stopped = ask::<StopScan>(&mut story.caller, &everything).await;
    assert_eq!(stopped.scans, [seen(&scan, ScanState::Cancelled)]);
    let last = told.state().await.unwrap();
    assert_eq!(seen(&last, last.state), stopped.scans[0]);
    assert_eq!(last.snapshot, stopped.after);
    assert_eq!(told.end().await.unwrap(), Ended::Finished);
    let listed = [seen(&scan, ScanState::Cancelled)];
    everybody.until(|it| *it == listed).await.unwrap();
    let nothing = answer::<StopScan>(&mut story.caller, &everything).await;
    assert_eq!(nothing.unwrap_err(), NOT_KNOWN);
}

#[tokio::test]
async fn a_search_has_its_time_and_ends_with_its_connection() {
    let mut story = Story::begins().await;
    let study = story.adapter(STUDY).await;
    // Too short a time is a second.
    let short = search(Some(&study), 0);
    let mut asked = story.caller.ask::<StartScan>(&short).await.unwrap();
    let scan = asked.answer().await.unwrap().unwrap();
    assert_eq!(
        (scan.adapter_key.as_deref(), scan.timeout_ms),
        (Some(&*study), 1_000)
    );
    let mut told = asked.then();
    let last = told.until(|it| it.state.is_over()).await.unwrap();
    assert_eq!(last.state, ScanState::Completed);
    assert!(last.snapshot.is_some());
    assert_eq!(told.end().await.unwrap(), Ended::Finished);
    // Whoever asks later hears the same.
    let mut later = story
        .caller
        .watch::<ScanProgress>(&scan.request_id)
        .await
        .unwrap();
    assert_eq!(later.state().await.unwrap(), last);
    assert_eq!(later.end().await.unwrap(), Ended::Finished);

    // Too long a time is a minute. Two searches, and only the one that is named ends.
    let long = search(Some(&study), u64::MAX);
    let first = ask::<StartScan>(&mut story.caller, &long).await;
    let second = ask::<StartScan>(&mut story.caller, &long).await;
    assert_eq!((first.timeout_ms, second.timeout_ms), (60_000, 60_000));
    let stopped = ask::<StopScan>(&mut story.caller, &that(&first)).await;
    assert_eq!(stopped.scans[0].request_id, first.request_id);
    let going = ask::<GetRequests>(&mut story.caller, &()).await.scans;
    assert!(
        going.contains(&seen(&second, ScanState::Searching)),
        "{going:?}"
    );

    let mut other = story.other().await;
    let mut everybody = other.watch::<Scans>(&()).await.unwrap();
    story.caller = story.other().await;
    let end = seen(&second, ScanState::Cancelled);
    everybody.until(|it| it.contains(&end)).await.unwrap();
}

/// Each connection has its share, and all together have no more than the daemon can tell of.
async fn begins_all_it_may(caller: &mut Caller, long: &params::StartScan) -> usize {
    for begun in 0..=16 {
        if let Err(refused) = answer::<StartScan>(caller, long).await {
            assert_eq!(refused, Refused::NotDone(NotDone::Busy));
            return begun;
        }
    }
    panic!("there is no end of them")
}

/// What another program does. Without one there is nothing to do here.
#[tokio::test]
async fn another_program_searches() {
    let Some(home) = Program::is_this_one() else {
        return;
    };
    let mut caller = enters(&home).await;
    Program::says(begins_all_it_may(&mut caller, &search(None, 60_000)).await);
    std::future::pending::<()>().await;
}

#[tokio::test]
async fn there_are_only_so_many_searches_at_once() {
    let mut story = Story::begins().await;
    let long = search(None, 60_000);
    // All connections of one program are counted together.
    let mut mine = 0;
    let mut callers = Vec::new();
    for _ in 0..3 {
        let mut caller = story.other().await;
        mine += begins_all_it_may(&mut caller, &long).await;
        callers.push(caller);
    }
    assert_eq!(mine, 16);
    // The last quarter is for whoever has none yet.
    let (mut others, mut begun) = (Vec::new(), Vec::new());
    for _ in 0..4 {
        let other = Program::begins(&story.home, "scans::another_program_searches").await;
        begun.push(other.first);
        others.push(other);
    }
    assert_eq!(begun, [16, 16, 1, 1]);
    let all = ask::<GetRequests>(&mut story.caller, &()).await.scans;
    assert_eq!(all.len(), 50);
    // One that has ended makes room, for everybody.
    let first = ask::<StopScan>(&mut callers[0], &params::StopScan::default()).await;
    assert_eq!(first.scans.len(), 16);
    ask::<StartScan>(&mut callers[2], &long).await;
}

#[tokio::test]
async fn a_search_that_cannot_be() {
    let mut story = Story::begins().await;
    let (study, attic) = (story.adapter(STUDY).await, story.adapter(ATTIC).await);
    let empty = Refused::Invalid {
        field: field_name!("adapter_key"),
        rule: Rule::Empty,
    };
    let said = |trouble| Refused::Said(NoScan::Said(trouble));
    for (key, refused) in [
        ("", empty),
        ("adapter-nobody", said(Trouble::NotThere)),
        (&*attic, said(Trouble::PoweredOff)),
    ] {
        let answer = answer::<StartScan>(&mut story.caller, &search(Some(key), 1)).await;
        assert_eq!(answer.unwrap_err(), refused);
    }
    // This adapter takes it, and then does not search.
    let on = SetPowered {
        adapter_key: Some(attic.clone()),
        powered: true,
    };
    ask::<Power>(&mut story.caller, &on).await;
    let answer = answer::<StartScan>(&mut story.caller, &search(Some(&attic), 1)).await;
    assert_eq!(answer.unwrap_err(), Refused::Said(NoScan::NotSearching));

    // The adapter is pulled out while it searches.
    let long = search(Some(&study), 1_000);
    let mut asked = story.caller.ask::<StartScan>(&long).await.unwrap();
    asked.answer().await.unwrap().unwrap();
    let server = story.bluez.object_server();
    let pulled = server.remove::<bluez::Adapter, _>(bluez::STUDY).await;
    pulled.unwrap();
    let mut told = asked.then();
    let last = told.until(|it| it.state.is_over()).await.unwrap();
    let not_there = ScanState::Failed(Fault::Said(Trouble::NotThere));
    assert_eq!(last.state, not_there);
    assert_eq!(told.end().await.unwrap(), Ended::Finished);
}

/// The adapter is pulled out, and there is nothing to end any more. Whoever stops a search then
/// gets what was wanted, and the search is not kept.
#[tokio::test]
async fn a_search_whose_adapter_is_gone_is_let_go() {
    let mut story = Story::begins().await;
    let study = story.adapter(STUDY).await;
    let long = search(Some(&study), 60_000);
    let scan = ask::<StartScan>(&mut story.caller, &long).await;
    let server = story.bluez.object_server();
    let pulled = server.remove::<bluez::Adapter, _>(bluez::STUDY).await;
    pulled.unwrap();
    let stopped = ask::<StopScan>(&mut story.caller, &that(&scan)).await;
    assert_eq!(stopped.scans.len(), 1);
    assert_eq!(stopped.scans[0].state, ScanState::Cancelled);
    let again = answer::<StopScan>(&mut story.caller, &that(&scan)).await;
    assert_eq!(again.unwrap_err(), NOT_KNOWN);
}

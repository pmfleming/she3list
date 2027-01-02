//! Readers that hang, answers that are large, and a daemon that goes away.
use std::{collections::HashMap, time::Duration};

use anyhow::{Context as _, Result, ensure};
use nm_api::{
    NmDaemon,
    events::HealthNews,
    network::{Connectivity, Health},
    operations::{Logs, Status as OperationStatus},
    params::{LogLevel, LogsParams, MAX_LOG_RECORDS},
    refusals::NoLogs,
    replies::RequestStatus,
    wifi::{Saved, Secrets, StatusChanged},
};
use shelllist_daemon_core::{
    api::{Call, Daemon as _, Watch},
    socket::{
        Arrived, Body, Ended, Event, FrameReader, FromDaemon, Header as _, Outgoing, Refused,
    },
};
use tokio::{
    io::{AsyncReadExt as _, AsyncWriteExt as _},
    net::UnixStream,
    time::{sleep, timeout},
};

use super::{
    Session, give, no, refuse, session, session_with, to_open_network, until, with,
    work::{begin, which},
};
use crate::{
    Config,
    log_store::{LogStore, Record},
    test_support::{
        peer::{PATIENCE, exchange},
        workflows::{DEVICE, Outcome},
    },
};

/// The most that one page of the log has, in records that are as large as they can be.
fn full_log(config: &mut Config) -> Result<()> {
    let records: Vec<_> = (0..40)
        .map(|number| Record {
            timestamp_ms: number,
            run_ms: 1,
            level: 3,
            target: "nm_daemon::test".into(),
            message: format!("{number} {}", "é🦀".repeat(4_000)),
            fields: "{}".into(),
        })
        .collect();
    let database = config.log_database();
    tokio::runtime::Handle::current().block_on(async {
        let mut store = LogStore::open(&database).await?;
        store.append(&records, 0).await
    })?;
    let (_, guard) = crate::logging::store_layer(database, config.default_log_file())?;
    config.logs = Some(guard.logs());
    // It is there as long as the process.
    std::mem::forget(guard);
    Ok(())
}

fn full_page() -> LogsParams {
    LogsParams {
        level: LogLevel::Trace,
        limit: MAX_LOG_RECORDS,
        ..LogsParams::default()
    }
}

#[test]
fn the_longest_answer_arrives_and_the_rest_is_asked_for_again() -> Result<()> {
    session_with(
        concat!(
            module_path!(),
            "::the_longest_answer_arrives_and_the_rest_is_asked_for_again"
        ),
        with([]),
        full_log,
        async |session| {
            let mut peer = session.peer().await?;
            let mut params = full_page();
            let mut seen = Vec::new();
            loop {
                let mut asked = peer.ask::<Logs>(&params).await?;
                // That it is no longer than it may be is looked at there.
                let page = asked.answer().await?.map_err(no)?;
                let first = page.records.first().context("an empty page")?.id;
                seen.extend(page.records.iter().rev().map(|record| record.id));
                if !page.more {
                    break;
                }
                ensure!(Logs::write_answer(&Ok(page))?.length() > 512 * 1024);
                params.before = Some(first);
            }
            assert_eq!(seen, (1..=40).rev().collect::<Vec<_>>());
            Ok(())
        },
    )
}

#[test]
fn a_daemon_that_logs_to_a_file_says_where() -> Result<()> {
    session_with(
        concat!(module_path!(), "::a_daemon_that_logs_to_a_file_says_where"),
        with([]),
        |config| {
            config.log_file = Some("/tmp/made-up.log".into());
            Ok(())
        },
        async |session| {
            let mut peer = session.peer().await?;
            let refused = refuse::<Logs>(&mut peer, &LogsParams::default()).await?;
            let file = NoLogs::InFile("/tmp/made-up.log".into());
            assert_eq!(refused, Refused::Said(file));
            Ok(())
        },
    )
}

/// Reads frames when it is told to, and not before.
struct Slow {
    stream: UnixStream,
    reader: FrameReader<FromDaemon>,
    events: HashMap<u64, Vec<(FromDaemon, Body)>>,
}

impl Slow {
    async fn open(session: &Session<'_>) -> Result<Self> {
        let (stream, _) = exchange(&session.socket, &NmDaemon::OPENING).await?;
        Ok(Self {
            stream,
            reader: FrameReader::new(),
            events: HashMap::new(),
        })
    }

    async fn send(&mut self, frame: Outgoing) -> Result<()> {
        for part in frame.parts() {
            self.stream.write_all(part).await?;
        }
        Ok(())
    }

    /// The next frame for this number.
    async fn next(&mut self, number: u64) -> Result<Body> {
        let mut buffer = vec![0; 64 * 1024];
        loop {
            let waiting = self.events.entry(number).or_default();
            if !waiting.is_empty() {
                return Ok(waiting.remove(0).1);
            }
            let count = timeout(PATIENCE, self.stream.read(&mut buffer)).await??;
            ensure!(count > 0, "the connection ended");
            let mut bytes = &buffer[..count];
            while let Some(arrived) = self.reader.feed(&mut bytes, |_| Some(1 << 27))? {
                if let Arrived::Frame { header, body } = arrived {
                    let waiting = self.events.entry(header.number()).or_default();
                    waiting.push((header, body));
                }
            }
        }
    }
}

/// Nobody else waits for it. What it does not take in is left out, and then it begins again.
#[test]
fn a_reader_that_hangs_misses_events_and_begins_again() -> Result<()> {
    session_with(
        concat!(
            module_path!(),
            "::a_reader_that_hangs_misses_events_and_begins_again"
        ),
        with([]),
        full_log,
        async |session| {
            let mut slow = Slow::open(session).await?;
            let watch = Outgoing::watch(1, Health::NUMBER, Health::write_part(&())?);
            slow.send(watch).await?;
            let Event::State(HealthNews::Listening) = Health::read_event(&slow.next(1).await?)?
            else {
                anyhow::bail!("a watch begins with what is");
            };
            // More than the kernel keeps for somebody who does not read.
            for number in [2, 3] {
                let page = Logs::write_params(&full_page())?;
                slow.send(Outgoing::call(number, Logs::NUMBER, page))
                    .await?;
            }
            sleep(Duration::from_millis(500)).await;

            let mut healthy = session.peer().await?;
            let mut health = healthy.watch::<Health>(&()).await?;
            assert_eq!(health.state().await?, HealthNews::Listening);
            // More than the 16 that the daemon keeps for a watch, and soon told: after 5 seconds
            // it would give up the one that hangs.
            for _ in 0..40 {
                let change = (120_u32, 60_u32, 7_u32);
                session
                    .emit(DEVICE, "Device", "StateChanged", &change)
                    .await?;
                let told = health.state().await?;
                ensure!(matches!(told, HealthNews::Changed(_)), "{told:?}");
            }
            give::<Connectivity>(&mut healthy, &()).await?;

            for number in [2, 3] {
                let page = Logs::read_answer(&slow.next(number).await?)?;
                ensure!(!page.map_err(no)?.records.is_empty());
            }
            let (mut missed, mut again) = (0, false);
            while !again {
                match Health::read_event(&slow.next(1).await?)? {
                    Event::Missed(count) => missed += count,
                    Event::State(HealthNews::Listening) => again = true,
                    Event::State(HealthNews::Changed(_)) => {}
                }
            }
            ensure!(missed > 0, "nothing was missed");
            Ok(())
        },
    )
}

/// It is given up after some seconds, and what it began ends with it. Nobody else hears of it.
#[test]
fn a_reader_that_never_reads_again_ends_alone() -> Result<()> {
    session_with(
        concat!(
            module_path!(),
            "::a_reader_that_never_reads_again_ends_alone"
        ),
        with([Outcome::AwaitingSecrets]),
        full_log,
        async |session| {
            let mut healthy = session.peer().await?;
            let mut stalled = session.peer().await?;
            begin(&mut stalled, &to_open_network()).await?;
            let waits = || session.state().current == Some(Outcome::AwaitingSecrets);
            until("the activation", waits).await?;
            stalled.hang();
            for _ in 0..3 {
                stalled.ask::<Logs>(&full_page()).await?;
            }
            let mut reads = 0;
            while session.state().deactivated.is_empty() {
                give::<Connectivity>(&mut healthy, &()).await?;
                reads += 1;
                ensure!(reads < 400, "it is never given up");
                sleep(Duration::from_millis(50)).await;
            }
            ensure!(reads > 1, "it did not wait at all");
            drop(stalled);
            give::<Connectivity>(&mut healthy, &()).await?;
            Ok(())
        },
    )
}

#[test]
fn a_daemon_that_goes_says_so_and_loses_no_answer() -> Result<()> {
    session(
        concat!(
            module_path!(),
            "::a_daemon_that_goes_says_so_and_loses_no_answer"
        ),
        with([Outcome::AwaitingSecrets]),
        async |session| {
            let mut peer = session.peer().await?;
            let mut status = peer.watch::<StatusChanged>(&()).await?;
            status.state().await?;
            let mut secrets = peer.watch::<Secrets>(&()).await?;
            secrets.state().await?;
            let (id, mut steps) = begin(&mut peer, &to_open_network()).await?;
            let waits = || session.state().current == Some(Outcome::AwaitingSecrets);
            until("the activation", waits).await?;
            let now = give::<OperationStatus>(&mut peer, &which(&id)).await?;
            ensure!(matches!(now, RequestStatus::Running { .. }), "{now:?}");
            // One call is under way, and NetworkManager takes its time.
            session.state().unanswered = Some(0);
            let mut asked = peer.ask::<Saved>(&()).await?;
            until("the call", || session.state().unanswered > Some(0)).await?;
            session.stop();
            assert_eq!(status.end().await?, Ended::Closing);
            assert_eq!(secrets.end().await?, Ended::Closing);
            assert_eq!(steps.end().await?, Ended::Closing);
            session.state().unanswered = None;
            asked.answer().await?.map_err(no)?;
            session.end().await?;
            // What was going on did not outlive it.
            ensure!(!session.state().deactivated.is_empty());
            ensure!(!session.socket.exists(), "the socket is still there");
            Ok(())
        },
    )
}

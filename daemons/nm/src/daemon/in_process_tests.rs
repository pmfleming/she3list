//! The daemon as a library call: no binary and no signal, with the made-up NetworkManager.
use std::{io::BufRead as _, path::PathBuf, time::Duration};

use anyhow::{Context as _, Result, anyhow, ensure};
use nm_api::{
    NmDaemon,
    network::Connectivity,
    params::LogLevel,
    wifi::{Saved, Status},
};
use shelllist_daemon_core::api::Daemon as _;
use tokio::{net::UnixStream, sync::oneshot, time::sleep};
use tracing_subscriber::layer::SubscriberExt as _;

use crate::{
    Config,
    cli::LogsOptions,
    daemon_secret::leftovers,
    log_store::{LogStore, Record},
    nm::ConnectionSettings,
    test_support::{
        bus::TestBus,
        peer::Peer,
        workflows::{FakeNm, Outcome, isolated_on_bus, isolated_with_buses},
    },
    variant::value_map,
};

#[test]
fn the_library_runs_and_stops_without_the_binary() -> Result<()> {
    isolated_on_bus(
        concat!(
            module_path!(),
            "::the_library_runs_and_stops_without_the_binary"
        ),
        |bus| {
            let fake = FakeNm::on_bus(bus, [])?;
            fake.state.lock().unwrap().current = Some(Outcome::Connected);
            tokio::runtime::Handle::current().block_on(start_ask_stop(Config::from_environment()))
        },
    )
}

fn socket(config: &Config) -> Result<PathBuf> {
    let folder = config.runtime_dir.as_ref().context("a runtime folder")?;
    Ok(folder.join(format!("{}.sock", NmDaemon::SOCKET)))
}

async fn start_ask_stop(config: Config) -> Result<()> {
    let socket = socket(&config)?;

    // Twice: the second one needs all that the first one held.
    for _ in 0..2 {
        let (stop, stopped) = oneshot::channel::<()>();
        let daemon = tokio::spawn(crate::run(config.clone(), async {
            let _ = stopped.await;
        }));
        let mut peer = loop {
            match Peer::open(NmDaemon, &socket).await {
                Ok(peer) => break peer,
                Err(_) if !daemon.is_finished() => sleep(Duration::from_millis(5)).await,
                Err(_) => return daemon.await?.context("the daemon ended"),
            }
        };
        let status = peer.call::<Status>(&()).await?.map_err(no)?;
        let status = status
            .status()
            .context("the daemon does not see the NetworkManager")?;
        ensure!(status.active, "not connected: {status:?}");
        peer.call::<Connectivity>(&()).await?.map_err(no)?;

        // A second one ends at once, and the first one goes on as it was.
        let second = crate::run(config.clone(), std::future::pending()).await;
        ensure!(second.is_err(), "two daemons on one socket");
        peer.call::<Status>(&()).await?.map_err(no)?;

        stop.send(()).ok().context("the daemon does not listen")?;
        daemon.await??;
        ensure!(!socket.exists(), "the socket is still there");
    }

    // A stop from before the start is not lost.
    crate::run(config, std::future::ready(())).await
}

fn no(refused: impl std::fmt::Debug) -> anyhow::Error {
    anyhow!("{refused:?}")
}

/// The ways out of a run.
#[derive(Clone, Copy, Debug)]
enum End {
    SystemBus,
    Panic,
    Stop,
}

/// All in one process, one after the other.
#[test]
fn nothing_of_one_run_is_left_for_the_next() -> Result<()> {
    isolated_with_buses(
        concat!(module_path!(), "::nothing_of_one_run_is_left_for_the_next"),
        || {
            for end in [End::Panic, End::Stop] {
                run_and_end(end).with_context(|| format!("{end:?}"))?;
            }
            Ok(())
        },
    )
}

/// It would go on without a NetworkManager, and nobody would start it again.
#[test]
fn the_daemon_ends_when_its_system_bus_is_lost() -> Result<()> {
    isolated_with_buses(
        concat!(
            module_path!(),
            "::the_daemon_ends_when_its_system_bus_is_lost"
        ),
        || {
            run_and_end(End::SystemBus)?;
            run_and_end(End::Stop)
        },
    )
}

fn run_and_end(end: End) -> Result<()> {
    let tokio = tokio::runtime::Handle::current();
    // There is no session bus, and the daemon has no use for one.
    let system = TestBus::at(&std::env::var("DBUS_SYSTEM_BUS_ADDRESS")?)?;
    let _fake = FakeNm::on_bus(&system, [])?;
    let watcher = system.connect()?;
    let before = names(&watcher)?;
    // One of its own, so that every task there is one of the daemon.
    let own = tokio::runtime::Runtime::new()?;
    let (stop, stopped) = oneshot::channel::<()>();
    let daemon = own.spawn(crate::run(Config::from_environment(), async move {
        let _ = stopped.await;
        assert!(!matches!(end, End::Panic), "made up");
    }));
    while !leftovers::is_settled() {
        ensure!(!daemon.is_finished(), "the daemon ended");
        std::thread::sleep(Duration::from_millis(5));
    }
    let left = leftovers::leave()?;
    ensure!(leftovers::count() == [1; 4], "nothing was left");

    let expected = match end {
        End::SystemBus => {
            drop(system);
            Some("the connection to the system bus is lost")
        }
        End::Panic | End::Stop => {
            stop.send(()).ok().context("the daemon does not listen")?;
            None
        }
    };
    let ended = async { tokio::time::timeout(Duration::from_secs(30), daemon).await };
    let ended = tokio.block_on(ended).context("the daemon goes on")?;
    if let End::Panic = end {
        ensure!(ended.is_err_and(|error| error.is_panic()), "no panic");
    } else {
        let error = ended?.err().map(|error| error.to_string());
        ensure!(error.as_deref() == expected, "{error:?}");
    }
    ensure!(left.is_refused(), "a secret is still taken");
    let count = leftovers::count();
    ensure!(count == [0; 4], "left: {count:?}");
    ensure!(left.is_retired(), "somebody still waits");
    // These end a moment later.
    if !matches!(end, End::SystemBus) {
        // NetworkManager would keep the agent of a connection that is still there.
        until_none("names are still on the system bus", || {
            Ok(names(&watcher)?.saturating_sub(before))
        })?;
    }
    until_none("tasks go on", || Ok(own.metrics().num_alive_tasks()))?;
    Ok(())
}

fn names(watcher: &crate::sync_dbus::Connection) -> Result<usize> {
    let names = watcher.block_on(async {
        let bus = zbus::fdo::DBusProxy::new(watcher.inner()).await?;
        bus.list_names().await
    })?;
    Ok(names.len())
}

fn until_none(what: &str, count: impl Fn() -> Result<usize>) -> Result<()> {
    let mut left = 0;
    for _ in 0..150 {
        left = count()?;
        if left == 0 {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    anyhow::bail!("{left} {what}");
}

/// NetworkManager knows an agent by its connection, and takes only one of a name.
#[test]
fn a_call_without_an_answer_does_not_keep_the_agent_after_the_end() -> Result<()> {
    isolated_on_bus(
        concat!(
            module_path!(),
            "::a_call_without_an_answer_does_not_keep_the_agent_after_the_end"
        ),
        |bus| {
            let fake = FakeNm::on_bus(bus, [])?;
            fake.state.lock().unwrap().settings = value_maps()?;
            let watcher = bus.connect()?;
            watcher.block_on(end_during_a_call(watcher.inner(), &fake))
        },
    )
}

fn value_maps() -> Result<ConnectionSettings> {
    let connection = [("id", "Example".into()), ("type", "802-11-wireless".into())];
    Ok([("connection".to_owned(), value_map(connection)?)].into())
}

async fn end_during_a_call(watcher: &zbus::Connection, fake: &FakeNm) -> Result<()> {
    let waiting = || fake.state.lock().unwrap().unanswered;
    let names = zbus::fdo::DBusProxy::new(watcher).await?;
    let before = names.list_names().await?.len();

    let run = Run::start(Config::from_environment()).await?;
    let mut caller = Peer::open(NmDaemon, &socket(&Config::from_environment())?).await?;
    fake.state.lock().unwrap().unanswered = Some(0);
    let _unanswered = caller.ask::<Saved>(&()).await?;
    while waiting() == Some(0) {
        sleep(Duration::from_millis(5)).await;
    }
    run.stop("").await?;

    // The bus learns of the end a moment later.
    let mut after = 0;
    for _ in 0..100 {
        after = names.list_names().await?.len();
        if after == before {
            return Ok(());
        }
        sleep(Duration::from_millis(20)).await;
    }
    anyhow::bail!("{after} names on the bus, and {before} before the daemon");
}

/// `debug logs` asks for as many pages as it needs, and says that the daemon is gone.
#[test]
fn the_command_reads_the_log_of_the_daemon() -> Result<()> {
    isolated_on_bus(
        concat!(module_path!(), "::the_command_reads_the_log_of_the_daemon"),
        |bus| {
            let _fake = FakeNm::on_bus(bus, [])?;
            let mut config = Config::from_environment();
            let written: Vec<_> = (1..=1200).map(numbered).collect();
            let database = config.log_database();
            tokio::runtime::Handle::current().block_on(async {
                let mut store = LogStore::open(&database).await?;
                store.append(&written, 0).await
            })?;
            let (_, guard) = crate::logging::store_layer(database, config.default_log_file())?;
            config.logs = Some(guard.logs());
            tokio::runtime::Handle::current().block_on(read_the_log(config))
        },
    )
}

fn numbered(number: i64) -> Record {
    Record {
        timestamp_ms: number,
        run_ms: 1,
        level: 3,
        target: "nm_daemon::test".into(),
        message: format!("number {number}"),
        fields: r#"{"ssid":"Example"}"#.into(),
    }
}

async fn read_the_log(config: Config) -> Result<()> {
    let (stop, stopped) = oneshot::channel::<()>();
    let daemon = tokio::spawn(crate::run(config.clone(), async {
        let _ = stopped.await;
    }));
    let socket = socket(&config)?;
    while UnixStream::connect(&socket).await.is_err() {
        ensure!(!daemon.is_finished(), "the daemon ended");
        sleep(Duration::from_millis(5)).await;
    }

    let options = LogsOptions {
        since: None,
        level: LogLevel::Debug,
        grep: None,
        limit: 1150,
        follow: false,
    };
    let lines = printed(&config, options.clone()).await?;
    assert_eq!(lines.len(), 1150);
    for (line, number) in lines.iter().zip(51..) {
        assert!(
            line.ends_with(&format!(
                r#"  INFO nm_daemon::test: number {number} ssid="Example""#
            )),
            "{line}"
        );
    }
    let one = LogsOptions {
        grep: Some("NUMBER 1200".into()),
        ..options.clone()
    };
    assert_eq!(
        printed(&config, one).await?,
        [r#"1970-01-01T00:00:01.200Z  INFO nm_daemon::test: number 1200 ssid="Example""#]
    );

    stop.send(()).ok().context("the daemon does not listen")?;
    daemon.await??;
    let error = printed(&config, options).await.unwrap_err();
    ensure!(error.to_string().contains("is not running"), "{error:#}");
    Ok(())
}

async fn printed(config: &Config, options: LogsOptions) -> Result<Vec<String>> {
    let config = config.clone();
    let (reader, mut output) = std::io::pipe()?;
    let lines = tokio::task::spawn_blocking(|| {
        std::io::BufReader::new(reader)
            .lines()
            .collect::<std::io::Result<_>>()
    });
    tokio::task::spawn_blocking(move || {
        crate::logs_command::print(&config, &options, &mut output, &mut std::io::sink())
    })
    .await??;
    lines.await?.context("read the output")
}

/// `debug logs --follow` goes on with the next daemon on the same log.
#[test]
fn the_command_follows_the_log_into_the_next_daemon() -> Result<()> {
    isolated_on_bus(
        concat!(
            module_path!(),
            "::the_command_follows_the_log_into_the_next_daemon"
        ),
        |bus| {
            let _fake = FakeNm::on_bus(bus, [])?;
            tokio::runtime::Handle::current().block_on(follow_a_restart(Config::from_environment()))
        },
    )
}

/// One run of the daemon, with a log of its own as in a process of its own.
struct Run {
    say: Box<dyn Fn(&str)>,
    log: crate::logging::LogGuard,
    stop: oneshot::Sender<()>,
    daemon: tokio::task::JoinHandle<Result<()>>,
}

impl Run {
    async fn start(mut config: Config) -> Result<Self> {
        let (layer, log) =
            crate::logging::store_layer(config.log_database(), config.default_log_file())?;
        let subscriber = tracing::Dispatch::new(tracing_subscriber::registry().with(layer));
        config.logs = Some(log.logs());
        let socket = socket(&config)?;
        let (stop, stopped) = oneshot::channel::<()>();
        let daemon = tokio::spawn(crate::run(config, async {
            let _ = stopped.await;
        }));
        while UnixStream::connect(&socket).await.is_err() {
            ensure!(!daemon.is_finished(), "the daemon ended");
            sleep(Duration::from_millis(5)).await;
        }
        Ok(Self {
            say: Box::new(move |what| {
                tracing::dispatcher::with_default(&subscriber, || tracing::info!("{what}"));
            }),
            log,
            stop,
            daemon,
        })
    }

    /// Logs one more when nobody can ask for it any more.
    async fn stop(self, last: &str) -> Result<()> {
        self.stop
            .send(())
            .ok()
            .context("the daemon does not listen")?;
        self.daemon.await??;
        (self.say)(last);
        drop(self.log);
        Ok(())
    }
}

async fn follow_a_restart(config: Config) -> Result<()> {
    let first = Run::start(config.clone()).await?;
    (first.say)("wanted: 1");

    let (reader, mut output) = std::io::pipe()?;
    let (sender, mut lines) = tokio::sync::mpsc::unbounded_channel();
    let reader = tokio::task::spawn_blocking(move || -> Result<()> {
        // Then the output is closed.
        for line in std::io::BufReader::new(reader).lines().take(5) {
            sender.send(line?)?;
        }
        Ok(())
    });
    let command = tokio::task::spawn_blocking({
        let config = config.clone();
        move || -> Result<String> {
            let options = LogsOptions {
                since: None,
                level: LogLevel::Debug,
                grep: Some("WANTED".into()),
                limit: 500,
                follow: true,
            };
            let mut notes = Vec::new();
            crate::logs_command::print(&config, &options, &mut output, &mut notes)?;
            Ok(String::from_utf8(notes)?)
        }
    });
    let mut expect = async |number: i32| {
        let line = lines.recv().await.context("the command has ended")?;
        ensure!(line.ends_with(&format!("wanted: {number}")), "{line}");
        Ok(())
    };
    expect(1).await?;
    (first.say)("wanted: 2");
    expect(2).await?;
    first.stop("wanted: 3").await?;

    let second = Run::start(config).await?;
    (second.say)("wanted: 4");
    expect(3).await?;
    expect(4).await?;
    (second.say)("wanted: 5");
    expect(5).await?;
    // Nobody reads any more: it ends while the daemon runs on and says nothing.
    reader.await??;
    let notes = command.await??;
    second.stop("").await?;
    ensure!(
        notes == "nm-daemon has stopped. Waiting for it to start again.\n",
        "{notes}"
    );
    Ok(())
}

//! What root has written down, for a person who may not open its database.
//!
//! [`serve`] answers one connection of `update_api::observations`, and the functions here ask
//! it. Root itself, a test and whoever names another database read the file.
use crate::{FILE_NAME, Store};
use anyhow::{Context, Result, bail, ensure};
use shelllist_daemon_core::{
    BlockingCaller,
    api::CallTo,
    blocking_caller::NoAnswer,
    socket::{Answer, Refused},
};
use shelllist_daemon_tokio::frames::{Asker, FrameLimits, serve_connection};
use shelllist_update_status::{JobStatus, Lane, RunRecord, Stored};
use std::{
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, PoisonError},
    time::{Duration, Instant, SystemTime},
};
use update_api::{
    UpdateObservations,
    building::BuildSettings,
    generations::JobSeen,
    observations::{self, CheckedRelease, Handler, LaneJob, Unreadable},
};

pub const SOCKET: &str = "/run/nixos-update-observations.sock";
pub const DATABASE: &str = "/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db";
const DEADLINE: Duration = Duration::from_secs(2);

/// The runs that are kept. `None` here and below: the worker has not written any yet.
pub fn history(database: &Path) -> Result<Option<Vec<RunRecord>>> {
    static MEMO: Memo<Option<Vec<RunRecord>>> = Memo::new();
    read::<observations::History>(database, &MEMO, local_history)
}
/// The last run of each lane, each of them once.
pub fn jobs(database: &Path) -> Result<Option<Vec<LaneJob>>> {
    static MEMO: Memo<Option<Vec<LaneJob>>> = Memo::new();
    read::<observations::Jobs>(database, &MEMO, local_jobs)
}
/// The newest releases that the last checks found.
pub fn releases(database: &Path) -> Result<Option<Vec<CheckedRelease>>> {
    static MEMO: Memo<Option<Vec<CheckedRelease>>> = Memo::new();
    read::<observations::Releases>(database, &MEMO, local_releases)
}
/// When the computer builds by itself.
pub fn builds(database: &Path) -> Result<Option<BuildSettings>> {
    static MEMO: Memo<Option<BuildSettings>> = Memo::new();
    read::<observations::Builds>(database, &MEMO, local_builds)
}
/// Keeps what the person has chosen. Only root can.
pub fn choose_builds(database: &Path, chosen: BuildSettings) -> Result<()> {
    Store::open(database, true, true)?.replace(BUILDS, &build_rows(chosen))
}
fn build_rows(chosen: BuildSettings) -> [(String, String); 2] {
    let row = |key: &str, on| (key.to_owned(), if on { ON } else { OFF }.to_owned());
    [
        row(IN_BACKGROUND, chosen.in_background),
        row(ON_BATTERY, chosen.on_battery),
    ]
}
fn read<M>(
    database: &Path,
    memo: &Memo<M::Result>,
    local: fn(&Path) -> Result<M::Result>,
) -> Result<M::Result>
where
    M: CallTo<UpdateObservations, Params = (), Refused = Unreadable>,
    M::Result: Clone,
{
    if database == Path::new(DATABASE) && !rustix::process::geteuid().is_root() {
        memo.read(database, Clock::now(), || remote::<M>(Path::new(SOCKET)))
    } else {
        local(database)
    }
}
/// The stat identity of the published database and its WAL. A committed write
/// changes one of them; reads never do (the reader may write only `-tshm`).
#[derive(Clone, Debug, PartialEq, Eq)]
struct Revision([Option<Stamp>; 2]);
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Stamp {
    device: u64,
    inode: u64,
    size: u64,
    modified: (i64, i64),
    changed: (i64, i64),
}
/// Timestamps are coarse: a second write in the same tick can leave a stamp
/// unchanged. As with racy-git, trust only stamps already this old when
/// observed, so any later write necessarily carries a different timestamp.
const SETTLED: Duration = Duration::from_secs(2);
/// Defence in depth against clock steps or writers that bypass timestamps: an
/// unchanged revision is still re-read from the system at least this often.
const MEMO_AGE: Duration = Duration::from_secs(3600);

impl Revision {
    /// None when either file is unreadable or too recently written to compare.
    fn observe(database: &Path, wall: SystemTime) -> Option<Self> {
        let mut wal = database.as_os_str().to_owned();
        wal.push("-wal");
        let settled = wall.checked_sub(SETTLED)?;
        let stamp = |path: &Path| -> Option<Option<Stamp>> {
            let metadata = match std::fs::symlink_metadata(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Some(None),
                metadata => metadata.ok()?,
            };
            let at = |seconds: i64, nanos: i64| {
                SystemTime::UNIX_EPOCH.checked_add(Duration::new(
                    u64::try_from(seconds).ok()?,
                    u32::try_from(nanos).ok()?,
                ))
            };
            let modified = at(metadata.mtime(), metadata.mtime_nsec())?;
            let changed = at(metadata.ctime(), metadata.ctime_nsec())?;
            (modified <= settled && changed <= settled).then_some(Some(Stamp {
                device: metadata.dev(),
                inode: metadata.ino(),
                size: metadata.size(),
                modified: (metadata.mtime(), metadata.mtime_nsec()),
                changed: (metadata.ctime(), metadata.ctime_nsec()),
            }))
        };
        Some(Self([stamp(database)?, stamp(Path::new(&wal))?]))
    }
}
#[derive(Clone, Copy)]
struct Clock {
    wall: SystemTime,
    monotonic: Instant,
}
impl Clock {
    fn now() -> Self {
        Self {
            wall: SystemTime::now(),
            monotonic: Instant::now(),
        }
    }
}
/// The last answer to one question of a person who may not open the database. Each question
/// starts a program of root that opens the store and may send the whole history, so an
/// unchanged, settled store is answered from memory instead.
struct Memo<T>(Mutex<Option<(Revision, Instant, T)>>);
impl<T: Clone> Memo<T> {
    const fn new() -> Self {
        Self(Mutex::new(None))
    }
    fn read(&self, database: &Path, clock: Clock, fetch: impl FnOnce() -> Result<T>) -> Result<T> {
        // Observed before the read: a write racing it changes the revision, so
        // the next call reads again instead of trusting this reply for it.
        let revision = Revision::observe(database, clock.wall);
        let last = || self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(revision) = &revision
            && let Some((known, at, answer)) = &*last()
            && known == revision
            && clock.monotonic.saturating_duration_since(*at) < MEMO_AGE
        {
            return Ok(answer.clone());
        }
        let result = fetch();
        *last() = match (revision, &result) {
            (Some(revision), Ok(answer)) => Some((revision, clock.monotonic, answer.clone())),
            _ => None,
        };
        result
    }
}
fn remote<M>(address: &Path) -> Result<M::Result>
where
    M: CallTo<UpdateObservations, Params = (), Refused = Unreadable>,
{
    let end = Instant::now() + DEADLINE;
    let stream = connect(address, 0).context("Connect to system observation reader")?;
    ask::<M>(stream, end)
}
/// Connects to a socket of the system. Whoever listens there has to be `owner`, which is root
/// everywhere but in a test.
pub fn connect(address: &Path, owner: u32) -> Result<UnixStream> {
    let socket = rustix::net::socket_with(
        rustix::net::AddressFamily::UNIX,
        rustix::net::SocketType::STREAM,
        rustix::net::SocketFlags::CLOEXEC | rustix::net::SocketFlags::NONBLOCK,
        None,
    )?;
    // Nonblocking connect also bounds admission when the activation queue is full.
    rustix::net::connect(&socket, &rustix::net::SocketAddrUnix::new(address)?)
        .with_context(|| format!("Connect to {}", address.display()))?;
    let stream = UnixStream::from(socket);
    let uid = rustix::net::sockopt::socket_peercred(&stream)?.uid;
    ensure!(
        uid.as_raw() == owner,
        "Somebody else listens at {}",
        address.display()
    );
    stream.set_nonblocking(false)?;
    Ok(stream)
}
fn ask<M>(stream: UnixStream, end: Instant) -> Result<M::Result>
where
    M: CallTo<UpdateObservations, Params = (), Refused = Unreadable>,
{
    let left = || end.saturating_duration_since(Instant::now());
    let mut reader = BlockingCaller::over(UpdateObservations, stream, left())
        .context("Ask the system observation reader")?;
    reader.call::<M>(&(), left()).map_err(|error| match error {
        NoAnswer::Refused(Refused::Said(Unreadable { why })) => anyhow::Error::msg(why),
        error => anyhow::anyhow!("System observation reader: {error}"),
    })
}
const BUILDS: &str = "builds";
const IN_BACKGROUND: &str = "in-background";
const ON_BATTERY: &str = "on-battery";
const ON: &str = "on";
const OFF: &str = "off";

fn local_builds(path: &Path) -> Result<Option<BuildSettings>> {
    let Some(rows) = Store::read_namespace(path, BUILDS, true)? else {
        return Ok(None);
    };
    // What is not one of the two words is never taken for a yes or a no.
    let chosen = |key: &str| match rows.iter().find(|(it, _)| it == key) {
        Some((_, word)) if word == ON => Ok(true),
        Some((_, word)) if word == OFF => Ok(false),
        _ => bail!("The setting {key} of the builds cannot be read"),
    };
    Ok(Some(BuildSettings {
        in_background: chosen(IN_BACKGROUND)?,
        on_battery: chosen(ON_BATTERY)?,
    }))
}
fn local_jobs(path: &Path) -> Result<Option<Vec<LaneJob>>> {
    Ok(Store::read_namespace(path, "jobs", true)?.map(|rows| lanes(&rows)))
}
#[expect(
    clippy::disallowed_methods,
    reason = "the rows of the ledger are JSON until \"state into the store\""
)]
fn local_releases(path: &Path) -> Result<Option<Vec<CheckedRelease>>> {
    let rows = Store::read_namespace(path, "releases", true)?;
    let decode = |(_, payload): &(String, String)| Ok(serde_json::from_str(payload)?);
    rows.map(|rows| rows.iter().map(decode).collect())
        .transpose()
}
/// Every lane has its own answer, so that one broken record does not hide the others.
fn lanes(rows: &[(String, String)]) -> Vec<LaneJob> {
    let job = |lane: Lane| {
        let Some((_, payload)) = rows.iter().find(|(key, _)| key == lane.as_str()) else {
            return JobSeen::NotRecorded;
        };
        match JobStatus::decode(payload.as_bytes()) {
            Ok(job) => JobSeen::Recorded(Box::new(job)),
            Err(error) => JobSeen::Unreadable {
                why: error.to_string(),
            },
        }
    };
    let lanes = Lane::ALL.iter();
    lanes
        .map(|&lane| LaneJob {
            lane,
            job: job(lane),
        })
        .collect()
}
fn local_history(path: &Path) -> Result<Option<Vec<RunRecord>>> {
    match std::fs::symlink_metadata(path) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        metadata => metadata?,
    };
    let store = Store::open(path, false, true)?;
    if !store.has_namespace("history")? {
        return Ok(None);
    }
    Ok(Some(store.runs()?))
}

/// Serves one connection that systemd has accepted. The program around it gives the
/// directory and says who may ask; the caller can name nothing. systemd bounds the lifetime of
/// a connection, how many there are, the memory and the privileges.
pub async fn serve(
    directory: &Path,
    stream: tokio::net::UnixStream,
    limits: FrameLimits,
    stop: impl Future<Output = ()>,
) -> Result<()> {
    let directory = directory.into();
    serve_connection(stream, Arc::new(Reader { directory }), limits, stop).await
}

struct Reader {
    directory: PathBuf,
}

shelllist_daemon_tokio::serve_tables! {
    service: Reader;
    daemon: UpdateObservations;
    tables: [observations];
}

impl Reader {
    async fn read<T: Send + 'static>(
        &self,
        local: fn(&Path) -> Result<T>,
    ) -> Answer<T, Unreadable> {
        let directory = self.directory.clone();
        let read = tokio::task::spawn_blocking(move || {
            trusted(&directory)?;
            local(&directory.join(FILE_NAME))
        });
        read.await
            .map_err(anyhow::Error::from)
            .flatten()
            .map_err(|error| {
                Refused::Said(Unreadable {
                    why: format!("{error:#}"),
                })
            })
    }
}

fn trusted(directory: &Path) -> Result<()> {
    match std::fs::symlink_metadata(directory) {
        Ok(metadata) => ensure!(
            metadata.is_dir()
                && metadata.uid() == rustix::process::geteuid().as_raw()
                && metadata.mode() & 0o022 == 0,
            "Untrusted system observation directory"
        ),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    Ok(())
}

impl Handler for Reader {
    type Caller = Asker;

    async fn history(&self, (): (), _: Asker) -> Answer<Option<Vec<RunRecord>>, Unreadable> {
        self.read(local_history).await
    }

    async fn jobs(&self, (): (), _: Asker) -> Answer<Option<Vec<LaneJob>>, Unreadable> {
        self.read(local_jobs).await
    }

    async fn releases(&self, (): (), _: Asker) -> Answer<Option<Vec<CheckedRelease>>, Unreadable> {
        self.read(local_releases).await
    }

    async fn builds(&self, (): (), _: Asker) -> Answer<Option<BuildSettings>, Unreadable> {
        self.read(local_builds).await
    }
}

#[cfg(test)]
#[expect(
    clippy::disallowed_methods,
    reason = "the rows of the ledger are JSON until \"state into the store\""
)]
mod tests;

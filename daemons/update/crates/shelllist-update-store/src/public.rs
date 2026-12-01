//! Fixed public observations across the system/user ownership boundary.
//! No caller supplies a database path, SQL, namespace string or privileged action
//! over the socket. Private stores and producer reads stay local.
use crate::{FILE_NAME, Store};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use shelllist_update_status::RunRecord;
use std::{
    io::{Read, Write},
    net::Shutdown,
    os::unix::{fs::MetadataExt, net::UnixStream},
    path::Path,
    sync::Mutex,
    time::{Duration, Instant, SystemTime},
};

pub const SOCKET: &str = "/run/nixos-update-observations.sock";
pub const DATABASE: &str = "/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db";
const MAX_REPLY: usize = 96 * 1024 * 1024;
const DEADLINE: Duration = Duration::from_secs(2);
type Rows = Vec<(String, String)>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Namespace {
    Jobs,
    Releases,
}
#[derive(Clone, Copy, PartialEq, Eq)]
enum Request {
    History,
    Namespace(Namespace),
}
impl Request {
    fn wire(self) -> &'static [u8] {
        match self {
            Self::History => b"1H",
            Self::Namespace(Namespace::Jobs) => b"1J",
            Self::Namespace(Namespace::Releases) => b"1R",
        }
    }
    fn decode(bytes: &[u8]) -> Result<Self> {
        match bytes {
            b"1H" => Ok(Self::History),
            b"1J" => Ok(Self::Namespace(Namespace::Jobs)),
            b"1R" => Ok(Self::Namespace(Namespace::Releases)),
            _ => anyhow::bail!("Unsupported observation request"),
        }
    }
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct History {
    pub runs: Vec<RunRecord>,
    pub errors: Vec<String>,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
enum Payload {
    History(Option<History>),
    Jobs(Option<Rows>),
    Releases(Option<Rows>),
}
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Reply {
    version: u8,
    result: std::result::Result<Payload, String>,
}

pub fn namespace(path: &Path, namespace: Namespace) -> Result<Option<Rows>> {
    let reply = read(path, Request::Namespace(namespace))?;
    match (namespace, reply) {
        (Namespace::Jobs, Payload::Jobs(rows)) | (Namespace::Releases, Payload::Releases(rows)) => {
            Ok(rows)
        }
        _ => anyhow::bail!("Observation response type mismatch"),
    }
}
pub fn history(path: &Path) -> Result<Option<History>> {
    match read(path, Request::History)? {
        Payload::History(history) => Ok(history),
        _ => anyhow::bail!("Observation response type mismatch"),
    }
}
fn read(path: &Path, request: Request) -> Result<Payload> {
    if path == Path::new(DATABASE) && !rustix::process::geteuid().is_root() {
        MEMO.read(Path::new(DATABASE), request, Clock::now(), || {
            remote(Path::new(SOCKET), request)
        })
    } else {
        local(path, request)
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
type Remembered = (Request, Revision, Instant, Payload);
/// Unprivileged callers' last reply per request. Each socket read starts a
/// sandboxed root reader that opens the store and may ship the whole history,
/// so an unchanged, settled store is answered from memory instead.
struct Memo(Mutex<Vec<Remembered>>);
static MEMO: Memo = Memo(Mutex::new(Vec::new()));
impl Memo {
    fn read(
        &self,
        database: &Path,
        request: Request,
        clock: Clock,
        fetch: impl FnOnce() -> Result<Payload>,
    ) -> Result<Payload> {
        // Observed before the read: a write racing it changes the revision, so
        // the next call reads again instead of trusting this reply for it.
        let revision = Revision::observe(database, clock.wall);
        let entries = || {
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
        };
        if let Some(revision) = &revision
            && let Some((.., payload)) = entries().iter().find(|(seen, known, at, _)| {
                *seen == request
                    && known == revision
                    && clock.monotonic.saturating_duration_since(*at) < MEMO_AGE
            })
        {
            return Ok(payload.clone());
        }
        let result = fetch();
        let mut entries = entries();
        entries.retain(|(seen, ..)| *seen != request);
        if let (Some(revision), Ok(payload)) = (revision, &result) {
            entries.push((request, revision, clock.monotonic, payload.clone()));
        }
        result
    }
}
fn remote(address: &Path, request: Request) -> Result<Payload> {
    let socket = rustix::net::socket_with(
        rustix::net::AddressFamily::UNIX,
        rustix::net::SocketType::STREAM,
        rustix::net::SocketFlags::CLOEXEC | rustix::net::SocketFlags::NONBLOCK,
        None,
    )?;
    // Nonblocking connect also bounds admission when the activation queue is full.
    rustix::net::connect(&socket, &rustix::net::SocketAddrUnix::new(address)?)
        .context("Connect to system observation reader")?;
    let mut stream = UnixStream::from(socket);
    ensure!(
        rustix::net::sockopt::socket_peercred(&stream)?
            .uid
            .is_root(),
        "Untrusted observation reader"
    );
    stream.set_nonblocking(false)?;
    exchange(&mut stream, request)
}
fn local(path: &Path, request: Request) -> Result<Payload> {
    match request {
        Request::Namespace(namespace) => {
            let (name, wrap): (&str, fn(Option<Rows>) -> Payload) = match namespace {
                Namespace::Jobs => ("jobs", Payload::Jobs),
                Namespace::Releases => ("releases", Payload::Releases),
            };
            Ok(wrap(Store::read_namespace(path, name, true)?))
        }
        Request::History => {
            match std::fs::symlink_metadata(path) {
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                    return Ok(Payload::History(None));
                }
                metadata => {
                    metadata?;
                }
            }
            let store = Store::open(path, false, true)?;
            if !store.has_namespace("history")? {
                return Ok(Payload::History(None));
            }
            Ok(Payload::History(Some(History {
                runs: store.runs()?,
                errors: store
                    .observations("import-errors")?
                    .into_iter()
                    .map(|(_, error)| error)
                    .collect(),
            })))
        }
    }
}

/// One accepted systemd connection. The executable supplies its embedded state
/// directory; the client supplies only one of three versioned two-byte opcodes.
/// systemd bounds connection lifetime, concurrency, memory and privileges.
pub fn serve(directory: &Path, mut input: impl Read, mut output: impl Write) -> Result<()> {
    let mut bytes = Vec::new();
    input.by_ref().take(3).read_to_end(&mut bytes)?;
    let result = Request::decode(&bytes).and_then(|request| {
        use std::os::unix::fs::MetadataExt;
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
        local(&directory.join(FILE_NAME), request)
    });
    let reply = Reply {
        version: 1,
        result: result.map_err(|error| format!("{error:#}")),
    };
    let mut encoded = Limited(Vec::new());
    if serde_json::to_writer(&mut encoded, &reply).is_err() {
        encoded.0.clear();
        serde_json::to_writer(
            &mut encoded,
            &Reply {
                version: 1,
                result: Err("Observation response exceeds byte limit".into()),
            },
        )?;
    }
    output.write_all(&(encoded.0.len() as u32).to_be_bytes())?;
    output.write_all(&encoded.0)?;
    output.flush()?;
    Ok(())
}
struct Limited(Vec<u8>);
impl Write for Limited {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        if bytes.len() > MAX_REPLY - self.0.len() {
            return Err(std::io::Error::other("Observation byte limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}
struct Timed<'a> {
    stream: &'a mut UnixStream,
    end: Instant,
}
impl Read for Timed<'_> {
    fn read(&mut self, bytes: &mut [u8]) -> std::io::Result<usize> {
        let remaining = self
            .end
            .checked_duration_since(Instant::now())
            .filter(|duration| !duration.is_zero())
            .ok_or_else(|| {
                std::io::Error::new(std::io::ErrorKind::TimedOut, "Observation reader timed out")
            })?;
        self.stream.set_read_timeout(Some(remaining))?;
        self.stream.read(bytes)
    }
}
fn exchange(stream: &mut UnixStream, request: Request) -> Result<Payload> {
    let end = Instant::now() + DEADLINE;
    stream.set_write_timeout(Some(DEADLINE))?;
    stream.write_all(request.wire())?;
    stream.shutdown(Shutdown::Write)?;
    let mut reader = Timed { stream, end };
    let mut size = [0; 4];
    reader
        .read_exact(&mut size)
        .context("Read system observation response")?;
    let size = u32::from_be_bytes(size) as usize;
    ensure!(size <= MAX_REPLY, "Observation response exceeds byte limit");
    let mut bytes = vec![0; size];
    reader.read_exact(&mut bytes)?;
    let reply: Reply = serde_json::from_slice(&bytes)?;
    ensure!(
        reply.version == 1,
        "Unsupported observation response version"
    );
    reply.result.map_err(anyhow::Error::msg)
}

#[cfg(test)]
mod tests;

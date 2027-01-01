//! The connection itself: one task that connects, reads, writes and connects again. What
//! the bytes are, a [`Wire`] says.
//!
//! A daemon of another build is a fault of the installation, and it would say the same each
//! time. So it is not tried again, neither after a pause nor when somebody asks. The task
//! waits until the socket is another one or gone, which is how another daemon begins or this
//! one ends. The kernel tells of that.

use std::io::{self, ErrorKind};
use std::os::fd::OwnedFd;
use std::os::unix::fs::MetadataExt as _;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_io::{Async, Timer};
use futures::AsyncReadExt as _;
use futures_lite::future::{or, pending, yield_now};
use rustix::fs::inotify;
use shelllist_daemon_core::ReadBuffer;

use crate::error::Why;
use crate::shared::{Shared, Turn, Wire};

/// After the daemon has stopped reading, for what it may still have to say.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// At the file of a socket, if the kernel does not tell of changes.
const LOOK_AGAIN: Duration = Duration::from_secs(60);

/// Whatever way the task ends, nobody is left waiting.
struct End<W: Wire>(Arc<Shared<W>>);

impl<W: Wire> Drop for End<W> {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Made before the task runs, so that it also counts if that never happens.
pub(crate) fn drive<W: Wire>(
    shared: Arc<Shared<W>>,
    path: PathBuf,
) -> impl Future<Output = ()> + Send {
    let end = End(shared);
    async move {
        let end = end;
        run(&end.0, &path).await;
    }
}

enum Ended {
    Why(Why),
    Turn(Turn),
}

async fn run<W: Wire>(shared: &Shared<W>, path: &Path) {
    // The socket of a daemon that cannot be used.
    let mut useless = None;
    loop {
        let another = async {
            if let Some(useless) = useless {
                another(path, useless).await;
                shared.another();
            }
            pending().await
        };
        match or(shared.turn(), another).await {
            Turn::End => return,
            Turn::GiveUp => continue,
            Turn::Connect => {}
        }
        useless = None;
        let socket = Socket::at(path);
        // Before the connection, which may have to write what time has made due.
        let turn = async { Ended::Turn(shared.turn().await) };
        let connection = async {
            match Async::<UnixStream>::connect(path).await {
                Ok(stream) => Ended::Why(talk(shared, &stream).await),
                Err(error) => Ended::Why(unreachable(&error)),
            }
        };
        match or(turn, connection).await {
            Ended::Why(why) => {
                useless = matches!(why, Why::Mismatch(_)).then_some(socket);
                shared.lost(why);
            }
            Ended::Turn(Turn::End) => return,
            Ended::Turn(Turn::GiveUp | Turn::Connect) => shared.lost(Why::Silent),
        }
    }
}

/// Which file it is that a daemon listens at. `None` if there is none.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Socket(Option<(u64, u64, i64, i64)>);

impl Socket {
    fn at(path: &Path) -> Self {
        let file = std::fs::symlink_metadata(path).ok();
        // A number of a file is given again soon, so its time counts too.
        Self(file.map(|it| (it.dev(), it.ino(), it.ctime(), it.ctime_nsec())))
    }
}

/// Waits until `useless` is not there any more. It only looks at the file.
async fn another(path: &Path, useless: Socket) {
    let folder = watched(path);
    // After the watch has begun, so that nothing falls between the two.
    while Socket::at(path) == useless {
        let told = match &folder {
            Some(folder) => folder.readable().await.is_ok(),
            None => false,
        };
        if let (Some(folder), true) = (&folder, told) {
            // Only that something has happened counts, and not what.
            let mut events = [0; 4096];
            while rustix::io::read(folder.get_ref(), &mut events).is_ok_and(|count| count > 0) {}
        } else {
            Timer::after(LOOK_AGAIN).await;
        }
    }
}

fn watched(path: &Path) -> Option<Async<OwnedFd>> {
    let watching = inotify::init(inotify::CreateFlags::NONBLOCK | inotify::CreateFlags::CLOEXEC);
    let folder = path.parent()?;
    let what =
        inotify::WatchFlags::CREATE | inotify::WatchFlags::MOVE | inotify::WatchFlags::DELETE;
    let watching = watching.ok()?;
    inotify::add_watch(&watching, folder, what).ok()?;
    Async::new(watching).ok()
}

fn unreachable(error: &io::Error) -> Why {
    match error.kind() {
        ErrorKind::NotFound | ErrorKind::ConnectionRefused => Why::NotRunning,
        _ => Why::Unreachable(error.to_string()),
    }
}

/// Of a connection that was there.
pub(crate) fn broken(error: &io::Error) -> Why {
    match error.kind() {
        ErrorKind::BrokenPipe | ErrorKind::ConnectionReset | ErrorKind::UnexpectedEof => {
            Why::Closed
        }
        _ => Why::Broken(error.to_string()),
    }
}

async fn talk<W: Wire>(shared: &Shared<W>, stream: &Async<UnixStream>) -> Why {
    if let Err(why) = shared.wire.open(shared.limits(), stream).await {
        return why;
    }
    shared.connected();
    // Reading never waits for anybody: the daemon ends a connection that is not read
    // for a few seconds.
    or(read(shared, stream), write(shared, stream)).await
}

async fn read<W: Wire>(shared: &Shared<W>, mut stream: &Async<UnixStream>) -> Why {
    let mut buffer = ReadBuffer::default();
    let mut reading = W::reading(shared.limits());
    loop {
        let count = match stream.read(buffer.space()).await {
            Ok(0) => return Why::Closed,
            Ok(count) => count,
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) => return broken(&error),
        };
        if let Err(why) = buffer.take(count, |bytes| W::read(shared, &mut reading, bytes)) {
            return why;
        }
        // A daemon that never stops talking must not keep the deadlines, the requests
        // and the other tasks of this thread from their turn.
        yield_now().await;
    }
}

async fn write<W: Wire>(shared: &Shared<W>, stream: &Async<UnixStream>) -> Why {
    loop {
        let message = std::future::poll_fn(|cx| shared.poll_next(cx)).await;
        if let Err(error) = W::send(stream, message).await {
            // Answers may still lie there, and `read` finds the end by itself.
            Timer::after(LAST_WORDS).await;
            return broken(&error);
        }
    }
}

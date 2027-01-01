//! The connection itself: one task that connects, reads, writes and connects again. What
//! the bytes are, a [`Wire`] says.

use std::io::{self, ErrorKind};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_io::{Async, Timer};
use futures::AsyncReadExt as _;
use futures_lite::future::{or, yield_now};
use shelllist_daemon_core::ReadBuffer;

use crate::error::Why;
use crate::shared::{Shared, Turn, Wire};

/// After the daemon has stopped reading, for what it may still have to say.
const LAST_WORDS: Duration = Duration::from_secs(1);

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
    loop {
        match shared.turn().await {
            Turn::End => return,
            Turn::GiveUp => continue,
            Turn::Connect => {}
        }
        // Before the connection, which may have to write what time has made due.
        let turn = async { Ended::Turn(shared.turn().await) };
        let connection = async {
            match Async::<UnixStream>::connect(path).await {
                Ok(stream) => Ended::Why(talk(shared, &stream).await),
                Err(error) => Ended::Why(unreachable(&error)),
            }
        };
        match or(turn, connection).await {
            Ended::Why(why) => shared.lost(why),
            Ended::Turn(Turn::End) => return,
            Ended::Turn(Turn::GiveUp | Turn::Connect) => shared.lost(Why::Silent),
        }
    }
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

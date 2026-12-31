//! The connection itself: one task that connects, reads, writes and connects again.

use std::io::{self, ErrorKind};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use async_io::{Async, Timer};
use futures::{AsyncReadExt as _, AsyncWriteExt as _};
use futures_lite::future::{or, yield_now};

use crate::error::Why;
use crate::lines::Lines;
use crate::shared::{Shared, Turn};

const READ: usize = 32 * 1024;
/// After the daemon has stopped reading, for what it may still have to say.
const LAST_WORDS: Duration = Duration::from_secs(1);

/// Whatever way the task ends, nobody is left waiting.
struct End(Arc<Shared>);

impl Drop for End {
    fn drop(&mut self) {
        self.0.stop();
    }
}

/// Made before the task runs, so that it also counts if that never happens.
pub(crate) fn drive(shared: Arc<Shared>, path: PathBuf) -> impl Future<Output = ()> + Send {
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

async fn run(shared: &Shared, path: &Path) {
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

async fn talk(shared: &Shared, stream: &Async<UnixStream>) -> Why {
    shared.connected();
    // Reading never waits for anybody: the daemon ends a connection that is not read
    // for a few seconds.
    or(read(shared, stream), write(shared, stream)).await
}

async fn read(shared: &Shared, mut stream: &Async<UnixStream>) -> Why {
    let mut part = vec![0; READ];
    let mut lines = Lines::new(shared.limits().line_bytes);
    loop {
        match stream.read(&mut part).await {
            Ok(0) => return Why::Closed,
            Ok(count) => lines.push(&part[..count]),
            Err(error) if error.kind() == ErrorKind::Interrupted => continue,
            Err(error) if error.kind() == ErrorKind::ConnectionReset => return Why::Closed,
            Err(error) => return Why::Broken(error.to_string()),
        }
        loop {
            match lines.next() {
                Ok(Some(line)) => {
                    if let Err(why) = shared.line(line) {
                        return why;
                    }
                }
                Ok(None) => break,
                Err(error) => return Why::Broken(error.to_string()),
            }
        }
        // A daemon that never stops talking must not keep the deadlines, the requests
        // and the other tasks of this thread from their turn.
        yield_now().await;
    }
}

async fn write(shared: &Shared, mut stream: &Async<UnixStream>) -> Why {
    loop {
        let line = std::future::poll_fn(|cx| shared.poll_line(cx)).await;
        if let Err(error) = stream.write_all(line.as_bytes()).await {
            // Answers may still lie there, and `read` finds the end by itself.
            Timer::after(LAST_WORDS).await;
            return match error.kind() {
                ErrorKind::BrokenPipe | ErrorKind::ConnectionReset => Why::Closed,
                _ => Why::Broken(error.to_string()),
            };
        }
    }
}

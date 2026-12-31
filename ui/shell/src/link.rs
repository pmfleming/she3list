//! Asking the running shell for something, over a socket in the user's runtime
//! folder, which nobody else can enter.
//!
//! One word per connection, and a few lines back. This is for scripts and tests;
//! the daemons are another matter, see [`crate::daemons`].

use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context as _, Result};
use async_net::unix::{UnixListener, UnixStream};
use futures::channel::mpsc::Sender;
use futures::channel::oneshot;
use futures::future::{Either, select};
use futures::{AsyncReadExt as _, AsyncWriteExt as _, SinkExt as _};
use gpui::BackgroundExecutor;

/// What can be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open,
    Close,
    Toggle,
    Status,
    Quit,
}

impl Command {
    const ALL: [(&str, Self); 5] = [
        ("open", Self::Open),
        ("close", Self::Close),
        ("toggle", Self::Toggle),
        ("status", Self::Status),
        ("quit", Self::Quit),
    ];

    pub fn parse(word: &str) -> Option<Self> {
        let found = Self::ALL.iter().find(|(name, _)| *name == word);
        found.map(|(_, command)| *command)
    }

    fn name(self) -> &'static str {
        let found = Self::ALL.iter().find(|(_, command)| *command == self);
        found.map_or("", |(name, _)| name)
    }
}

/// A command, and where its answer goes.
pub type Asked = (Command, oneshot::Sender<String>);

/// Longer than any command.
const LONGEST: usize = 32;
/// One that connects and then says nothing keeps the others waiting no longer than
/// this.
const PATIENCE: Duration = Duration::from_secs(1);

/// Listens at `path`. Call only with the lock: it removes what an earlier shell
/// left there.
pub async fn serve(path: PathBuf, timer: BackgroundExecutor, mut commands: Sender<Asked>) {
    let _ = std::fs::remove_file(&path);
    let listener = match UnixListener::bind(&path) {
        Ok(listener) => listener,
        Err(error) => {
            log::error!("cannot listen at {}: {error}", path.display());
            return;
        }
    };
    loop {
        let stream = match listener.accept().await {
            Ok((stream, _)) => stream,
            Err(error) => {
                log::warn!("a caller was lost: {error}");
                // Such as too many open files: do not spin.
                timer.timer(PATIENCE).await;
                continue;
            }
        };
        let answer = std::pin::pin!(answer(stream, &mut commands));
        if let Either::Right(_) = select(answer, timer.timer(PATIENCE)).await {
            log::warn!("a caller was too slow");
        }
    }
}

async fn answer(mut stream: UnixStream, commands: &mut Sender<Asked>) {
    let mut line = Vec::new();
    let mut part = [0; LONGEST];
    while !line.contains(&b'\n') && line.len() < LONGEST {
        match stream.read(&mut part).await {
            Ok(0) | Err(_) => break,
            Ok(count) => line.extend_from_slice(&part[..count]),
        }
    }
    let word = String::from_utf8_lossy(&line);
    let answer = match Command::parse(word.trim()) {
        None => "unknown command\n".into(),
        Some(command) => {
            let (reply, answer) = oneshot::channel();
            if commands.send((command, reply)).await.is_err() {
                return;
            }
            answer.await.unwrap_or_default()
        }
    };
    let _ = stream.write_all(answer.as_bytes()).await;
}

/// Asks the shell that listens at `path`.
pub fn ask(path: &Path, command: Command) -> Result<String> {
    let mut stream =
        std::os::unix::net::UnixStream::connect(path).context("she3list does not run")?;
    writeln!(stream, "{}", command.name())?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer)?;
    Ok(answer)
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use platform::events::listen;

    use super::*;

    #[test]
    fn commands_have_one_name_each() {
        for (name, command) in Command::ALL {
            assert_eq!(Command::parse(name), Some(command));
            assert_eq!(command.name(), name);
        }
        assert_eq!(Command::parse(""), None);
        assert_eq!(Command::parse("Open"), None);
    }

    /// Runs what is ready until `done`. The socket is real and wakes the executor
    /// from another thread, so there is no telling when.
    fn run(cx: &mut TestAppContext, done: impl Fn() -> bool) {
        for _ in 0..500 {
            cx.run_until_parked();
            if done() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("nothing came");
    }

    #[gpui::test]
    fn who_says_nothing_keeps_nobody_waiting(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let name = format!("she3list-test-{}.sock", std::process::id());
        let path = std::env::temp_dir().join(name);
        // What a crash leaves.
        drop(std::os::unix::net::UnixListener::bind(&path).unwrap());
        let timer = cx.executor();
        let source = {
            let path = path.clone();
            |commands| serve(path, timer, commands)
        };
        let _serving = cx.update(|cx| {
            listen(cx, 1, source, |(command, reply): Asked, _| {
                let _ = reply.send(format!("{} heard", command.name()));
            })
        });
        run(cx, || {
            std::os::unix::net::UnixStream::connect(&path).is_ok()
        });

        let _silent = std::os::unix::net::UnixStream::connect(&path).unwrap();
        let asking = {
            let path = path.clone();
            std::thread::spawn(move || ask(&path, Command::Status).unwrap())
        };
        // Time passes only when the test says so.
        for _ in 0..500 {
            cx.executor().advance_clock(PATIENCE);
            cx.run_until_parked();
            if asking.is_finished() {
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(asking.is_finished(), "nobody answered");
        assert_eq!(asking.join().unwrap(), "status heard");
        std::fs::remove_file(path).unwrap();
    }
}

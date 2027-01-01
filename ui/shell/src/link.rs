//! Asking the running shell for something, over a socket in the user's runtime
//! folder, which nobody else can enter.
//!
//! One command per connection, and a few lines back. This is for scripts and tests;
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

use crate::panels::{NAMES, Which};

/// What can be asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Command {
    Open(Which),
    /// Whichever is open.
    Close,
    Toggle(Which),
    Status,
    Quit,
}

impl Command {
    /// What it is as text: a word, and for some the name of a panel after it. Without
    /// a name the first panel is meant.
    pub fn parse(text: &str) -> Option<Self> {
        let mut words = text.split(' ');
        let (word, name) = (words.next()?, words.next());
        if words.next().is_some() {
            return None;
        }
        let which = match name {
            Some(name) => NAMES.iter().position(|it| *it == name)?,
            None => 0,
        };
        match (word, name) {
            ("open", _) => Some(Self::Open(which)),
            ("toggle", _) => Some(Self::Toggle(which)),
            ("close", None) => Some(Self::Close),
            ("status", None) => Some(Self::Status),
            ("quit", None) => Some(Self::Quit),
            _ => None,
        }
    }

    fn text(self) -> String {
        match self {
            Self::Open(which) => format!("open {}", NAMES[which]),
            Self::Toggle(which) => format!("toggle {}", NAMES[which]),
            Self::Close => "close".into(),
            Self::Status => "status".into(),
            Self::Quit => "quit".into(),
        }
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
    writeln!(stream, "{}", command.text())?;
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
        for text in [
            "close",
            "status",
            "quit",
            "open media",
            "toggle time-weather",
            "toggle audio",
        ] {
            let command = Command::parse(text).unwrap();
            assert_eq!(command.text(), text);
            assert!(text.len() < LONGEST);
        }
        assert_eq!(Command::parse("toggle"), Some(Command::Toggle(0)));
        for text in [
            "",
            "Open",
            "open nothing",
            "open time",
            "close media",
            "open media now",
        ] {
            assert_eq!(Command::parse(text), None, "{text}");
        }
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
                let _ = reply.send(format!("{} heard", command.text()));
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

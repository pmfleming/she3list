//! What a command of root says in the journal while it runs.
use super::Fixture;
use std::{
    io::{BufRead as _, BufReader},
    process::{Child, ExitStatus, Stdio},
    sync::mpsc::{Receiver, channel},
    time::Duration,
};

const PATIENCE: Duration = Duration::from_secs(20);

/// A command of root as a process of its own, as a unit starts it, and what it says in the
/// journal.
pub struct Running {
    pub child: Child,
    lines: Receiver<String>,
    said: Vec<String>,
}

impl Running {
    pub fn start(f: &Fixture, words: &[&str]) -> Self {
        let mut command = f.worker(words[0]);
        command.args(&words[1..]).stderr(Stdio::piped());
        let mut child = command.spawn().unwrap();
        let stderr = BufReader::new(child.stderr.take().unwrap());
        let (say, lines) = channel();
        std::thread::spawn(move || {
            for line in stderr.lines().map_while(Result::ok) {
                let _ = say.send(line);
            }
        });
        let said = Vec::new();
        Self { child, lines, said }
    }

    pub fn build_pending(f: &Fixture) -> Self {
        Self::start(f, &["admin", "build-pending"])
    }

    /// Waits until the journal has this. Gives up when the program ends or takes too long.
    pub async fn says(&mut self, text: &str) {
        let end = tokio::time::Instant::now() + PATIENCE;
        loop {
            self.said.extend(self.lines.try_iter());
            if self.said.iter().any(|line| line.contains(text)) {
                return;
            }
            let ended = self.child.try_wait().unwrap();
            if ended.is_some() || tokio::time::Instant::now() > end {
                let _ = self.child.kill();
                panic!("{text:?} is not said ({ended:?}): {:#?}", self.said);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }

    /// What systemd does to a unit that is stopped.
    pub fn is_told_to_end(&self) {
        let pid = nix::unistd::Pid::from_raw(i32::try_from(self.child.id()).unwrap());
        nix::sys::signal::kill(pid, nix::sys::signal::Signal::SIGTERM).unwrap();
    }

    /// Everything that it has said, when it has ended, and well.
    pub async fn ends(self) -> Vec<String> {
        let (status, said) = self.end().await;
        assert!(status.success(), "{status}: {said:#?}");
        said
    }

    /// How it has ended, and everything that it has said.
    pub async fn end(mut self) -> (ExitStatus, Vec<String>) {
        let end = tokio::time::Instant::now() + PATIENCE;
        let status = loop {
            if let Some(status) = self.child.try_wait().unwrap() {
                break status;
            }
            if tokio::time::Instant::now() > end {
                let _ = self.child.kill();
                panic!("it does not end: {:#?}", self.said);
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        };
        self.said.extend(self.lines.iter());
        (status, self.said)
    }
}

pub fn times(said: &[String], text: &str) -> usize {
    said.iter().filter(|line| line.contains(text)).count()
}

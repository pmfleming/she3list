//! Every external effect has its own process group. The group, not just its
//! leader, is killed on completion/error/cancellation before an operation returns.
use anyhow::{Context, Result, bail, ensure};
use nix::{
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use std::{
    ffi::OsStr,
    process::Stdio,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::Command,
    time::{Instant, sleep},
};

#[derive(Clone)]
pub struct Runner {
    pub path: String,
    pub cancelled: Arc<AtomicBool>,
    pub grace: Duration,
    pub timeout: Duration,
}
struct Group(Pid);
impl Drop for Group {
    fn drop(&mut self) {
        let _ = killpg(self.0, Signal::SIGKILL);
    }
}
impl Runner {
    pub fn new(path: String) -> Self {
        Self {
            path,
            cancelled: Arc::new(AtomicBool::new(false)),
            grace: Duration::from_secs(2),
            timeout: Duration::from_secs(6 * 3600),
        }
    }
    pub fn cleanup(&self) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            timeout: Duration::from_secs(120),
            ..self.clone()
        }
    }
    pub fn check_cancelled(&self) -> Result<()> {
        ensure!(!self.cancelled.load(Ordering::SeqCst), "update interrupted");
        Ok(())
    }
    pub async fn run<S: AsRef<OsStr>>(
        &self,
        program: impl AsRef<OsStr>,
        args: &[S],
    ) -> Result<Vec<u8>> {
        self.check_cancelled()?;
        let mut command = Command::new(program.as_ref());
        command
            .args(args)
            .env_clear()
            .env("PATH", &self.path)
            .env("HOME", "/root")
            .env("LANG", "C.UTF-8")
            .env("NIX_CONFIG", "max-jobs = 1\ncores = 2")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .process_group(0)
            .kill_on_drop(true);
        let mut child = command
            .spawn()
            .with_context(|| format!("start {:?}", program.as_ref()))?;
        let group = Group(Pid::from_raw(
            child.id().context("missing child pid")? as i32
        ));
        let stdout = child.stdout.take().context("missing stdout")?;
        // Bound output (Git blobs, JSON, Nix paths) and never deadlock on a full pipe.
        let mut reader = tokio::spawn(async move {
            let mut bytes = Vec::new();
            stdout
                .take(64 * 1024 * 1024 + 1)
                .read_to_end(&mut bytes)
                .await?;
            Ok::<_, std::io::Error>(bytes)
        });
        let deadline = Instant::now() + self.timeout;
        let mut stopping = None;
        let mut exit = None;
        let mut captured = None;
        loop {
            if captured.is_none() && reader.is_finished() {
                let bytes = (&mut reader).await??;
                if bytes.len() > 64 * 1024 * 1024 {
                    drop(group);
                    child.wait().await?;
                    bail!("subprocess output exceeded limit");
                }
                captured = Some(bytes);
            }
            if stopping.is_none()
                && (self.cancelled.load(Ordering::SeqCst) || Instant::now() >= deadline)
            {
                let _ = killpg(group.0, Signal::SIGTERM);
                stopping = Some(Instant::now() + self.grace);
            }
            if exit.is_none() {
                exit = child.try_wait()?;
            }
            if let Some(until) = stopping {
                // Do not return when the leader exits: descendants get the same deadline.
                if Instant::now() >= until {
                    break;
                }
            } else if exit.is_some() {
                break;
            }
            sleep(Duration::from_millis(20)).await;
        }
        drop(group); // includes grandchildren whose leader already exited
        let status = match exit {
            Some(status) => status,
            None => child.wait().await?,
        };
        let bytes = if let Some(bytes) = captured {
            bytes
        } else {
            match tokio::time::timeout(Duration::from_secs(2), &mut reader).await {
                Ok(result) => result??,
                Err(_) => {
                    reader.abort();
                    bail!("subprocess output remained open after group cleanup");
                }
            }
        };
        ensure!(
            stopping.is_none(),
            "update command interrupted or timed out"
        );
        ensure!(
            status.success(),
            "command {:?} exited with {status}",
            program.as_ref()
        );
        ensure!(
            bytes.len() <= 64 * 1024 * 1024,
            "subprocess output exceeded limit"
        );
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn failure_is_not_empty_success() {
        let r = Runner::new(std::env::var("PATH").unwrap());
        assert!(r.run("sh", &["-c", "exit 42"]).await.is_err());
    }
    #[tokio::test]
    async fn caller_environment_is_not_inherited() {
        let r = Runner::new(std::env::var("PATH").unwrap());
        let bytes = r.run("env", &[] as &[&str]).await.unwrap();
        let text = String::from_utf8(bytes).unwrap();
        assert!(!text.contains("PYTHONPATH="));
        assert!(!text.contains("BASH_ENV="));
        assert!(text.contains("GIT_NO_REPLACE_OBJECTS=1"));
    }
    #[tokio::test]
    async fn kills_descendants_after_leader_exits() {
        let t = tempfile::tempdir().unwrap();
        let marker = t.path().join("escaped");
        let mut r = Runner::new(std::env::var("PATH").unwrap());
        r.timeout = Duration::from_millis(100);
        r.grace = Duration::from_millis(50);
        // Child closes stdout, ignores TERM and would write after supervisor returns.
        let script = format!(
            "(trap '' TERM; exec >/dev/null; sleep 0.5; touch '{}') & wait",
            marker.display()
        );
        assert!(r.run("sh", &["-c", &script]).await.is_err());
        sleep(Duration::from_millis(700)).await;
        assert!(!marker.exists());
    }
}

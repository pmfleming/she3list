//! Every external effect owns a process group, cleaned on completion, error or
//! cancellation. Output and exit futures stay in this scope: no detached readers.
use anyhow::{Context, Result, ensure};
use nix::{
    sys::signal::{Signal, killpg},
    unistd::Pid,
};
use std::{
    ffi::OsStr,
    future::Future,
    io::Write,
    path::Path,
    process::{ExitStatus, Stdio},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use tokio::{
    io::AsyncReadExt,
    process::{Child, ChildStderr, ChildStdout, Command},
    time::{sleep, timeout},
};

/// How long an interrupted activation may keep running before it is signalled.
/// Stopping `switch-to-configuration` midway leaves units half switched, which
/// is worse than a late cancellation; a normal switch finishes well within it.
/// Unit stop and start timeouts allow two of these (activation, then rollback).
pub const ACTIVATION_GRACE: Duration = Duration::from_secs(10 * 60);

#[derive(Clone)]
pub struct Runner {
    pub path: Arc<str>,
    pub cancelled: Arc<AtomicBool>,
    pub timed_out: Arc<AtomicBool>,
    /// Of a runner for a build, and nobody else's: see [`Runner::for_a_build`].
    battery_low: Arc<AtomicBool>,
    /// TERM-to-KILL interval for an interrupted process group.
    pub grace: Duration,
    /// Extra time an interrupted activation runs unsignalled (see `activate`).
    pub activation_grace: Duration,
    pub timeout: Duration,
}
struct Group(Pid);
impl Drop for Group {
    fn drop(&mut self) {
        let _ = killpg(self.0, Signal::SIGKILL);
    }
}
impl Runner {
    pub fn new(path: impl Into<Arc<str>>) -> Self {
        Self {
            path: path.into(),
            cancelled: Arc::new(AtomicBool::new(false)),
            timed_out: Arc::new(AtomicBool::new(false)),
            battery_low: Arc::new(AtomicBool::new(false)),
            grace: Duration::from_secs(2),
            activation_grace: ACTIVATION_GRACE,
            timeout: Duration::from_secs(6 * 3600),
        }
    }
    pub fn cleanup(&self) -> Self {
        Self {
            cancelled: Arc::new(AtomicBool::new(false)),
            timed_out: Arc::new(AtomicBool::new(false)),
            battery_low: Arc::new(AtomicBool::new(false)),
            timeout: Duration::from_secs(120),
            ..self.clone()
        }
    }
    /// The same for a build, which a low battery stops. What follows the build goes on with
    /// the runner that this one came from.
    #[must_use]
    pub(crate) fn for_a_build(&self) -> Self {
        Self {
            battery_low: Arc::new(AtomicBool::new(false)),
            ..self.clone()
        }
    }
    pub(crate) fn stop_for_battery(&self) {
        self.battery_low.store(true, Ordering::SeqCst);
    }
    pub fn check_cancelled(&self) -> Result<()> {
        match self.interruption() {
            Some(reason) => Err(reason.into()),
            None => Ok(()),
        }
    }
    /// Run one operation with SIGTERM, SIGINT and this runner's deadline wired
    /// to its flags. Handlers exist before the operation is first polled, so no
    /// effect starts unprotected. The operation is never dropped: it observes
    /// the flags and finishes its own cleanup (process groups, recovery,
    /// journals) before its locks are released and this returns.
    pub async fn supervise<T>(&self, operation: impl Future<Output = T>) -> Result<T> {
        use tokio::signal::unix::{SignalKind, signal};
        let mut term = signal(SignalKind::terminate())?;
        let mut interrupt = signal(SignalKind::interrupt())?;
        tokio::pin!(operation);
        let cancelled = async {
            let reason = tokio::select! {
                _ = term.recv() => Interruption::Cancelled,
                _ = interrupt.recv() => Interruption::Cancelled,
                _ = sleep(self.timeout) => Interruption::TimedOut,
            };
            let flag = match reason {
                Interruption::Cancelled => &self.cancelled,
                _ => &self.timed_out,
            };
            flag.store(true, Ordering::SeqCst);
            eprintln!("{reason}; finishing cleanup before exit");
        };
        Ok(tokio::select! { result = &mut operation => result, _ = cancelled => operation.await })
    }
    pub async fn run<S: AsRef<OsStr>>(
        &self,
        program: impl AsRef<OsStr>,
        args: &[S],
    ) -> Result<Vec<u8>> {
        self.execute(program.as_ref(), args, Duration::ZERO).await
    }
    /// Activate `system` (`switch` or `boot`). Cancellation and deadlines let a
    /// running activation finish, for up to `activation_grace`, before the
    /// ordinary TERM/KILL; one that completes reports its real result.
    pub async fn activate(&self, system: &Path, verb: &str) -> Result<Vec<u8>> {
        let program = system.join("bin/switch-to-configuration");
        self.execute(program.as_os_str(), &[verb], self.activation_grace)
            .await
    }
    async fn execute<S: AsRef<OsStr>>(
        &self,
        program: &OsStr,
        args: &[S],
        settle: Duration,
    ) -> Result<Vec<u8>> {
        self.check_cancelled()?;
        let mut child = self
            .command(program)?
            .args(args)
            .spawn()
            .with_context(|| format!("start {program:?}"))?;
        let pid = Pid::from_raw(child.id().context("missing child pid")? as i32);
        let mut group = Some(Group(pid));
        let stdout = child.stdout.take().context("missing stdout")?;
        let stderr = child.stderr.take().context("missing stderr")?;
        let result = async {
            let output = async { tokio::try_join!(capture(stdout), capture_stderr(stderr)) };
            let exit = self.wait(&mut child, pid, settle);
            tokio::pin!(output, exit);
            let (status, (bytes, stderr)) = tokio::select! {
                bytes = &mut output => { let bytes = bytes?; (exit.await?, bytes) },
                status = &mut exit => {
                    let status = status?;
                    // Close descendants' inherited pipes before draining stdout.
                    drop(group.take());
                    let bytes = timeout(Duration::from_secs(2), output).await.context("subprocess output remained open after group cleanup")??;
                    (status, bytes)
                }
            };
            if !status.success() {
                return Err(CommandFailure { program: program.to_string_lossy().into_owned(), code: status.code(), stderr }.into());
            }
            Ok(bytes)
        }.await;
        drop(group); // also runs on read errors, timeout, or abandoned futures
        child.wait().await?;
        result
    }
    fn command(&self, program: &OsStr) -> Result<Command> {
        // Source commands also run unprivileged. Never borrow caller HOME, but
        // don't force that user to write Nix's cache beneath /root either.
        let user = nix::unistd::User::from_uid(nix::unistd::geteuid())?
            .context("execution user missing")?;
        let mut command = Command::new(program);
        command
            .env_clear()
            .env("PATH", self.path.as_ref())
            .env("HOME", user.dir)
            .env("LANG", "C.UTF-8")
            .env("NIX_CONFIG", "max-jobs = 1\ncores = 2")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_NO_REPLACE_OBJECTS", "1")
            .env("GIT_OPTIONAL_LOCKS", "0")
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .process_group(0)
            .kill_on_drop(true);
        Ok(command)
    }
    async fn wait(&self, child: &mut Child, pid: Pid, settle: Duration) -> Result<ExitStatus> {
        let reason = tokio::select! {
            status = child.wait() => return Ok(status?),
            reason = self.interrupted() => reason,
        };
        if !settle.is_zero()
            && let Ok(status) = timeout(settle, child.wait()).await
        {
            return Ok(status?);
        }
        let _ = killpg(pid, Signal::SIGTERM);
        // Always grant the group the full grace period, even if its
        // leader exits on TERM while a descendant ignores the signal.
        sleep(self.grace).await;
        Err(reason.into())
    }
    fn interruption(&self) -> Option<Interruption> {
        if self.cancelled.load(Ordering::SeqCst) {
            Some(Interruption::Cancelled)
        } else if self.timed_out.load(Ordering::SeqCst) {
            Some(Interruption::TimedOut)
        } else if self.battery_low.load(Ordering::SeqCst) {
            Some(Interruption::BatteryLow)
        } else {
            None
        }
    }
    pub(crate) async fn interrupted(&self) -> Interruption {
        timeout(self.timeout, async {
            loop {
                if let Some(reason) = self.interruption() {
                    return reason;
                }
                sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or(Interruption::TimedOut)
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Interruption {
    Cancelled,
    TimedOut,
    BatteryLow,
}
impl std::fmt::Display for Interruption {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Cancelled => "update interrupted",
            Self::TimedOut => "update timed out",
            Self::BatteryLow => "the battery is low, so the build was stopped",
        })
    }
}
impl std::error::Error for Interruption {}

#[derive(Debug)]
pub struct CommandFailure {
    pub program: String,
    pub code: Option<i32>,
    pub stderr: String,
}
impl std::fmt::Display for CommandFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "command {:?} exited with {}\n{}",
            self.program,
            self.code
                .map_or("a signal".into(), |code| format!("status {code}")),
            self.stderr
        )
    }
}
impl std::error::Error for CommandFailure {}

async fn capture_stderr(mut stderr: ChildStderr) -> Result<String> {
    let mut tail = Vec::new();
    let mut buffer = [0; 4096];
    loop {
        let count = stderr.read(&mut buffer).await?;
        if count == 0 {
            break;
        }
        // Journal/terminal output remains complete; only the saved tail is bounded.
        let _ = std::io::stderr().write_all(&buffer[..count]);
        tail.extend_from_slice(&buffer[..count]);
        if tail.len() > 8192 {
            tail.drain(..tail.len() - 8192);
        }
    }
    Ok(String::from_utf8_lossy(&tail).into_owned())
}

async fn capture(stdout: ChildStdout) -> Result<Vec<u8>> {
    let mut bytes = Vec::new();
    stdout
        .take(64 * 1024 * 1024 + 1)
        .read_to_end(&mut bytes)
        .await?;
    ensure!(
        bytes.len() <= 64 * 1024 * 1024,
        "subprocess output exceeded limit"
    );
    Ok(bytes)
}

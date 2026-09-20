"""Privileged, finite update jobs. systemd schedules; the session bar only reads status.

AI effects are native Python; system transactions retain a private tested helper.
No shell command or executable path is accepted from an IPC caller or CLI argument.
"""
from __future__ import annotations

import argparse
import contextlib
from dataclasses import asdict, dataclass
from enum import StrEnum
import fcntl
import json
import os
from pathlib import Path
import selectors
import signal
import subprocess
import sys
import tempfile
import time
import uuid
from typing import Iterator


class Operation(StrEnum):
    CHECK = "check-delayed"
    RUN = "run-delayed"
    CATCH_UP = "catch-up-delayed"
    APPLY = "apply-delayed"
    APPROVE = "approve-current"
    AI_UPDATE = "ai-update"
    AI_STALE = "ai-stale"
    RUNTIME = "check-runtime"


class Phase(StrEnum):
    STARTING = "starting"
    CHECKING = "checking"
    BUILDING = "building"
    VERIFYING = "verifying"
    STAGING = "staging"
    STAGED = "staged"
    RECOVERING = "recovering"
    APPROVED = "approved"
    BLOCKED = "blocked"
    QUEUED = "queued"
    READY = "ready"
    CURRENT = "current"
    ACTIVATED = "activated"
    SKIPPED = "skipped"
    STALE = "stale"


@dataclass(frozen=True)
class Config:
    state_directory: str
    system_engine: str
    ai_engine: str
    runtime_path: str

    @classmethod
    def load(cls, path: Path) -> Config:
        config = cls(**json.loads(path.read_text()))
        for value in (config.state_directory, config.system_engine, config.ai_engine):
            if not Path(value).is_absolute():
                raise ValueError("Worker configuration paths must be absolute")
        return config


@dataclass(frozen=True)
class Job:
    operation: Operation
    arguments: tuple[str, ...] = ()

    def __post_init__(self) -> None:
        if self.operation == Operation.APPROVE:
            if len(self.arguments) != 1 or not Path(self.arguments[0]).is_absolute():
                raise ValueError("Approval requires the absolute successful-rebuild manifest path")
        elif self.operation == Operation.CHECK:
            if self.arguments not in ((), ("manual",), ("auto",)):
                raise ValueError("Check mode must be manual or auto")
        elif self.arguments:
            raise ValueError("Unexpected update arguments")

    @property
    def lane(self) -> str:
        return {Operation.AI_UPDATE: "ai-tools", Operation.AI_STALE: "ai-tools-stale"}.get(self.operation, "system")

    @property
    def family(self) -> str:
        return "ai-tools" if self.lane.startswith("ai-tools") else "system"

    def command(self, config: Config) -> list[str]:
        if self.operation in (Operation.AI_UPDATE, Operation.AI_STALE):
            return [config.ai_engine, "update" if self.operation == Operation.AI_UPDATE else "check-stale"]
        if self.operation == Operation.RUNTIME:
            return [config.ai_engine, "check-runtime"]
        return [config.system_engine, self.operation.value, *self.arguments]


@dataclass
class Status:
    schema_version: int
    id: str
    operation: str
    status: str
    phase: str
    started_at: int
    updated_at: int
    finished_at: int | None
    exit_code: int | None
    pid: int
    boot_id: str
    process_start: str
    error: str | None = None


def process_identity(pid: int) -> str:
    # comm may contain spaces and parentheses; fields after its final ')' start at 3.
    return Path(f"/proc/{pid}/stat").read_text().rsplit(")", 1)[1].split()[19]


def atomic_status(path: Path, status: Status) -> None:
    fd, temporary = tempfile.mkstemp(prefix=".job-", dir=path.parent)
    try:
        with os.fdopen(fd, "w") as stream:
            os.fchmod(stream.fileno(), 0o644)
            json.dump(asdict(status), stream, sort_keys=True)
            stream.write("\n")
            stream.flush()
            os.fsync(stream.fileno())
        os.replace(temporary, path)
        directory = os.open(path.parent, os.O_RDONLY | os.O_DIRECTORY)
        try:
            os.fsync(directory)
        finally:
            os.close(directory)
    finally:
        Path(temporary).unlink(missing_ok=True)


@contextlib.contextmanager
def exclusive(path: Path) -> Iterator[bool]:
    # StateDirectory is root-owned and not writable by session clients.
    fd = os.open(path, os.O_CREAT | os.O_RDWR | os.O_NOFOLLOW, 0o600)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except BlockingIOError:
            yield False
        else:
            yield True
    finally:
        os.close(fd)


def supervise(command: list[str], env: dict[str, str], status: Status, path: Path,
              *, deadline_seconds: float = 6 * 3600, grace_seconds: float = 120) -> int:
    read_fd, original_write_fd = os.pipe()
    # Private helpers reserve FDs 8 and 9 for their existing deployment/state locks.
    write_fd = fcntl.fcntl(original_write_fd, fcntl.F_DUPFD_CLOEXEC, 100)
    os.close(original_write_fd)
    os.set_blocking(read_fd, False)
    child: subprocess.Popen | None = None
    interrupted = False
    stop_at: float | None = None
    old_handlers = {}

    def stop(_signum: int, _frame: object) -> None:
        nonlocal interrupted, stop_at
        interrupted = True
        if child is not None and child.poll() is None and stop_at is None:
            stop_at = time.monotonic() + grace_seconds
            with contextlib.suppress(ProcessLookupError):
                os.killpg(child.pid, signal.SIGTERM)

    try:
        child = subprocess.Popen(command, env={**env, "UPDATE_WORKER_PROGRESS_FD": str(write_fd)},
                                 stdin=subprocess.DEVNULL, pass_fds=(write_fd,), start_new_session=True)
        os.close(write_fd)
        write_fd = -1
        for signum in (signal.SIGTERM, signal.SIGINT):
            old_handlers[signum] = signal.signal(signum, stop)
        deadline = time.monotonic() + deadline_seconds
        pending = b""
        with selectors.DefaultSelector() as selector:
            selector.register(read_fd, selectors.EVENT_READ)
            while True:
                if time.monotonic() >= deadline:
                    stop(signal.SIGTERM, None)
                if stop_at is not None and time.monotonic() >= stop_at and child.poll() is None:
                    with contextlib.suppress(ProcessLookupError):
                        os.killpg(child.pid, signal.SIGKILL)
                for _key, _events in selector.select(timeout=0.1):
                    data = os.read(read_fd, 4096)
                    if not data:
                        selector.unregister(read_fd)
                        continue
                    pending += data
                    while b"\n" in pending:
                        line, pending = pending.split(b"\n", 1)
                        try:
                            phase = Phase(line.decode("ascii"))
                        except (ValueError, UnicodeDecodeError):
                            continue
                        status.phase = phase.value
                        status.updated_at = int(time.time())
                        atomic_status(path, status)
                    if len(pending) > 128:
                        raise ValueError("Private update helper sent an oversized progress record")
                if child.poll() is not None:
                    # Drain final progress records emitted immediately before exit.
                    if not selector.get_map():
                        break
                    if not selector.select(timeout=0):
                        break
        code = child.wait()
        return 143 if interrupted else (128 - code if code < 0 else code)
    finally:
        # A status I/O failure must never orphan privileged update effects.
        if child is not None and child.poll() is None:
            with contextlib.suppress(ProcessLookupError):
                os.killpg(child.pid, signal.SIGTERM)
            try:
                child.wait(timeout=grace_seconds)
            except subprocess.TimeoutExpired:
                with contextlib.suppress(ProcessLookupError):
                    os.killpg(child.pid, signal.SIGKILL)
                child.wait()
        for signum, handler in old_handlers.items():
            signal.signal(signum, handler)
        os.close(read_fd)
        if write_fd >= 0:
            os.close(write_fd)


def run_job(config: Config, job: Job) -> int:
    environment = {"PATH": config.runtime_path, "HOME": "/root", "LANG": "C.UTF-8",
                   "NIX_CONFIG": "max-jobs = 1\ncores = 2"}
    if job.operation == Operation.RUNTIME:
        return subprocess.run(job.command(config), env=environment, check=False).returncode
    directory = Path(config.state_directory) / "jobs"
    directory.mkdir(parents=True, exist_ok=True, mode=0o755)
    with exclusive(directory / f"{job.family}.lock") as acquired:
        if not acquired:
            # Do not overwrite the active job's status. Approval must not lie.
            return 75 if job.operation == Operation.APPROVE else 0
        now = int(time.time())
        status = Status(1, str(uuid.uuid4()), job.operation.value, "running", Phase.STARTING,
                        now, now, None, None, os.getpid(),
                        Path("/proc/sys/kernel/random/boot_id").read_text().strip(), process_identity(os.getpid()))
        path = directory / f"{job.lane}.json"
        atomic_status(path, status)
        try:
            code = supervise(job.command(config), environment, status, path,
                             deadline_seconds=7200 if job.family == "ai-tools" else 21600)
        except Exception as error:
            print(f"Update worker failed: {error}", file=sys.stderr)
            code = 1
        status.status = "completed" if code == 0 else ("interrupted" if code in (130, 137, 143) else "failed")
        status.finished_at = status.updated_at = int(time.time())
        status.exit_code = code
        status.error = None if code == 0 else f"Update job exited with status {code}; inspect its systemd journal."
        atomic_status(path, status)
        return code


def main() -> int:
    os.umask(0o022)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=list(Operation))
    parser.add_argument("arguments", nargs="*")
    args = parser.parse_args()
    try:
        job = Job(Operation(args.operation), tuple(args.arguments))
        config = Config.load(Path(os.environ["UPDATE_WORKER_CONFIG"]))
        if job.operation != Operation.RUNTIME and os.geteuid() != 0:
            parser.error("Update jobs must be started through the privileged systemd service")
        return run_job(config, job)
    except (KeyError, ValueError, OSError) as error:
        parser.error(str(error))
    return 2


if __name__ == "__main__":
    raise SystemExit(main())

"""Native AI-profile updater; invoked only through the worker's private wrapper."""
from __future__ import annotations

import argparse
import contextlib
from dataclasses import dataclass
import fcntl
import json
import os
from pathlib import Path
import pwd
import shutil
import signal
import stat
import subprocess
import sys
import tarfile
import tempfile
import time
from typing import Callable, Iterator


MANAGED_INPUT = "nixpkgs-unstable"
RUNTIME_COMMANDS = ("git", "nix", "runuser", "notify-send")


@dataclass(frozen=True)
class Config:
    flake_directory: str
    state_directory: str
    notify_user: str
    stale_seconds: int = 4 * 60 * 60
    notify_interval: int = 6 * 60 * 60

    @classmethod
    def load(cls, path: Path) -> Config:
        config = cls(**json.loads(path.read_text()))
        if not all(Path(value).is_absolute() for value in
                   (config.flake_directory, config.state_directory)):
            raise ValueError("AI updater configuration paths must be absolute")
        if config.stale_seconds <= 0 or config.notify_interval <= 0:
            raise ValueError("AI updater intervals must be positive")
        return config


class Interrupted(Exception):
    def __init__(self, signum: int):
        super().__init__(f"AI updater interrupted by signal {signum}")
        self.exit_code = 128 + signum


def worker_progress(phase: str) -> None:
    descriptor = os.environ.get("UPDATE_WORKER_PROGRESS_FD", "")
    if descriptor.isascii() and descriptor.isdecimal():
        # As with the old helper, losing the progress pipe is not a transaction failure.
        with contextlib.suppress(OSError):
            os.write(int(descriptor), (phase + "\n").encode("ascii"))


def atomic_write(path: Path, data: bytes) -> None:
    fd, temporary = tempfile.mkstemp(prefix=".ai-", dir=path.parent)
    try:
        with os.fdopen(fd, "wb") as stream:
            os.fchmod(stream.fileno(), 0o644)
            stream.write(data)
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
    # Keep the legacy lock pathname: an older generation may still be running.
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


def without_managed_input(path: Path) -> dict:
    lock = json.loads(path.read_bytes())
    nodes = lock["nodes"]
    inputs = nodes[lock["root"]]["inputs"]
    managed = inputs.pop(MANAGED_INPUT)
    if not isinstance(managed, str) or managed not in nodes:
        raise ValueError("Managed input is not a direct lock node")
    if managed in inputs.values():
        raise ValueError("Managed node is also a different root input")
    del nodes[managed]
    return lock


def locks_match_except_managed_input(left: Path, right: Path) -> bool:
    try:
        return without_managed_input(left) == without_managed_input(right)
    except (OSError, ValueError, KeyError, TypeError, AttributeError):
        # Corrupt/incompatible cached locks must never replace the live baseline.
        return False


def notify_desktop(user: str, summary: str, body: str) -> None:
    try:
        uid = pwd.getpwnam(user).pw_uid
        bus = Path(f"/run/user/{uid}/bus")
        if not stat.S_ISSOCK(bus.stat().st_mode):
            return
        subprocess.run(["runuser", "-u", user, "--", "notify-send", "--urgency=critical",
                        "--app-name=nixos-ai-tools", summary, body],
                       env={**os.environ, "DBUS_SESSION_BUS_ADDRESS": f"unix:path={bus}"},
                       stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
                       stderr=subprocess.DEVNULL, timeout=15, check=False)
    except (KeyError, OSError, subprocess.TimeoutExpired):
        pass  # No login/bus or notification service must not break updates.


class Updater:
    def __init__(self, config: Config, *, progress: Callable[[str], None] = worker_progress,
                 notify: Callable[[str, str, str], None] = notify_desktop,
                 clock: Callable[[], float] = time.time):
        self.config = config
        self.flake = Path(config.flake_directory)
        self.state = Path(config.state_directory)
        self.progress = progress
        self.notify = notify
        self.clock = clock

    @staticmethod
    def run(command: list[str], **kwargs) -> subprocess.CompletedProcess:
        # Descendants stay in the worker-supervised process group. No shell or
        # user-supplied executable is used, and the wrapper fixes PATH.
        return subprocess.run(command, stdin=subprocess.DEVNULL, check=True, **kwargs)

    def git(self, *arguments: str, **kwargs) -> subprocess.CompletedProcess:
        return self.run(["git", "-c", f"safe.directory={self.flake}", "-C", str(self.flake),
                         *arguments], **kwargs)

    def timestamp(self, name: str) -> int:
        try:
            text = (self.state / name).read_text().strip()
            return int(text) if text.isascii() and text.isdecimal() else 0
        except (OSError, ValueError):
            return 0

    def notification(self, marker: str, summary: str, body: str) -> None:
        now = int(self.clock())
        previous = self.timestamp(marker)
        # A clock rollback must not suppress notifications indefinitely.
        if previous and 0 <= now - previous < self.config.notify_interval:
            return
        self.notify(self.config.notify_user, summary, body)
        atomic_write(self.state / marker, f"{now}\n".encode())

    def record_success(self, phase: str) -> None:
        atomic_write(self.state / "last-success", f"{int(self.clock())}\n".encode())
        for marker in ("last-failure-notification", "last-stale-notification"):
            (self.state / marker).unlink(missing_ok=True)
        self.progress(phase)

    def check_stale(self) -> None:
        self.state.mkdir(parents=True, exist_ok=True)
        successful = self.timestamp("last-success")
        if successful and 0 <= int(self.clock()) - successful < self.config.stale_seconds:
            self.progress("current")
            return
        self.progress("stale")
        self.notification("last-stale-notification", "AI tools have not updated recently",
                          "No successful check has completed within four hours. "
                          "Inspect nixos-ai-tools-update.service.")

    def create_stage(self, temporary: Path) -> tuple[Path, str]:
        stage = temporary / "flake"
        stage.mkdir()
        revision = self.git("rev-parse", "--verify", "HEAD", capture_output=True, text=True).stdout.strip()
        # Archive HEAD, not arbitrary dirty source files. Stream into a temporary
        # file rather than buffering a repository or running a shell pipeline.
        with tempfile.TemporaryFile() as archive:
            self.git("archive", "--format=tar", revision, stdout=archive)
            archive.seek(0)
            with tarfile.open(fileobj=archive) as source:
                source.extractall(stage, filter="data")
        live_lock = self.flake / "flake.lock"
        saved_lock = self.state / "flake.lock"
        baseline = saved_lock if locks_match_except_managed_input(saved_lock, live_lock) else live_lock
        shutil.copyfile(baseline, stage / "flake.lock")
        return stage, revision

    def update(self) -> None:
        self.state.mkdir(parents=True, exist_ok=True)
        try:
            with exclusive(self.state / "update.lock") as acquired:
                if not acquired:
                    self.progress("skipped")
                    print("Another AI-tools update is already running.", flush=True)
                    return
                self.progress("checking")
                with tempfile.TemporaryDirectory(prefix="update-ai-tools-") as temporary:
                    self.update_stage(Path(temporary))
        except Exception:
            # Do not mask the original failure with notification/state I/O errors.
            with contextlib.suppress(Exception):
                self.notification("last-failure-notification", "AI tool update failed",
                                  "The update did not complete. Inspect: "
                                  "journalctl -u nixos-ai-tools-update.service")
            raise

    def update_stage(self, temporary: Path) -> None:
        stage, revision = self.create_stage(temporary)
        candidate = temporary / "flake.lock"
        self.run(["nix", "flake", "update", MANAGED_INPUT, "--flake", f"path:{stage}",
                  "--output-lock-file", str(candidate)])
        shutil.copyfile(candidate, stage / "flake.lock")
        current = self.state / "current"
        saved_lock = self.state / "flake.lock"
        saved_revision = self.state / "source-revision"
        if (current.is_symlink() and current.exists() and saved_lock.is_file()
                and saved_revision.is_file() and candidate.read_bytes() == saved_lock.read_bytes()
                and revision == saved_revision.read_text().strip()):
            self.record_success("current")
            print("Claude, Codex, Pi, and T3 Code are already current.", flush=True)
            return
        self.progress("building")
        # Extension compatibility gates the shared profile. Never replace this
        # with a temporary out-link and rename: Nix must root the stable pathname.
        self.run(["nix", "build", "--no-link", "--print-build-logs",
                  f"path:{stage}#checks.x86_64-linux.pi-extensions"])
        self.run(["nix", "build", "--print-build-logs", "--out-link", str(current),
                  f"path:{stage}#packages.x86_64-linux.aiTools"])
        atomic_write(saved_lock, candidate.read_bytes())
        atomic_write(saved_revision, (revision + "\n").encode())
        self.record_success("activated")
        print(f"Activated the newest checked AI-tool profile at {current.resolve()}.", flush=True)


def main() -> int:
    os.umask(0o022)
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("operation", choices=("update", "check-stale", "check-runtime"))
    args = parser.parse_args()

    def interrupt(signum: int, _frame: object) -> None:
        raise Interrupted(signum)

    for signum in (signal.SIGTERM, signal.SIGINT):
        signal.signal(signum, interrupt)
    try:
        missing = [command for command in RUNTIME_COMMANDS if shutil.which(command) is None]
        if missing:
            raise ValueError("Missing runtime commands: " + ", ".join(missing))
        if args.operation == "check-runtime":
            print("AI-tools updater runtime is complete.")
            return 0
        config = Config.load(Path(os.environ["AI_TOOLS_CONFIG"]))
        if os.geteuid() != 0:
            parser.error("AI updates must be started through the privileged worker")
        updater = Updater(config)
        if args.operation == "update":
            updater.update()
        else:
            updater.check_stale()
        return 0
    except Interrupted as error:
        print(error, file=sys.stderr)
        return error.exit_code
    except (KeyError, ValueError, OSError, tarfile.TarError, subprocess.CalledProcessError) as error:
        print(f"AI updater failed: {error}", file=sys.stderr)
        return error.returncode if isinstance(error, subprocess.CalledProcessError) and error.returncode > 0 else 1


if __name__ == "__main__":
    raise SystemExit(main())

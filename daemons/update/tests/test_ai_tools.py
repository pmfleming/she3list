import copy
from dataclasses import asdict
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
import ai_tools
from ai_tools import Config, Updater, atomic_write, exclusive, locks_match_except_managed_input
from worker import Config as WorkerConfig, Job, Operation, Phase, Status, run_job, supervise


BASE_LOCK = {
    "nodes": {
        "root": {"inputs": {"nixpkgs": "stable", "nixpkgs-unstable": "fast", "local": "local"}},
        "stable": {"locked": {"rev": "stable-a"}},
        "fast": {"locked": {"rev": "fast-a"}},
        "local": {"locked": {"rev": "local-a"}},
    },
    "root": "root",
    "version": 7,
}


def write_json(path, value):
    path.write_text(json.dumps(value, sort_keys=True, indent=2) + "\n")


# Only this fake executable is named `nix` on the test updater's PATH. All output
# and out-links remain under a TemporaryDirectory; it never talks to a daemon.
FAKE_NIX = r'''
import json
from pathlib import Path
import sys
import time
root = Path(__file__).resolve().parent.parent
args = sys.argv[1:]
with (root / "calls").open("a") as log:
    log.write(json.dumps(args) + "\n")
scenario = json.loads((root / "scenario.json").read_text())
if args[:2] == ["flake", "update"]:
    stage = Path(args[args.index("--flake") + 1].removeprefix("path:"))
    lock = json.loads((stage / "flake.lock").read_text())
    (root / "observed-source").write_text((stage / "source").read_text())
    (root / "observed-lock").write_text(json.dumps(lock))
    lock["nodes"]["fast"]["locked"]["rev"] = scenario.get("revision", "fast-b")
    if scenario.get("fail") == "update":
        raise SystemExit(23)
    Path(args[args.index("--output-lock-file") + 1]).write_text(json.dumps(lock, sort_keys=True, indent=2) + "\n")
elif args[0] == "build" and "--no-link" in args:
    assert args[-1].endswith("#checks.x86_64-linux.pi-extensions")
    if scenario.get("sleep"):
        (root / "sleeping").touch()
        time.sleep(60)
    if scenario.get("fail") == "extensions":
        raise SystemExit(24)
elif args[0] == "build" and "--out-link" in args:
    assert args[-1].endswith("#packages.x86_64-linux.aiTools")
    if scenario.get("fail") == "profile":
        raise SystemExit(25)
    link = Path(args[args.index("--out-link") + 1])
    assert link == root / "state/current", "Must root the stable profile pathname"
    (root / "new-profile").mkdir(exist_ok=True)
    temporary = link.with_name("fake-nix-new-link")
    temporary.symlink_to(root / "new-profile")
    temporary.replace(link)
else:
    raise AssertionError(args)
'''


@unittest.skipUnless(shutil.which("git"), "Git unavailable")
class AiToolsTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.flake = self.root / "flake"
        self.state = self.root / "state"
        self.bin = self.root / "bin"
        for directory in (self.flake, self.state, self.bin, self.root / "old-profile", self.root / "new-profile"):
            directory.mkdir()
        self.config = Config(str(self.flake), str(self.state), "nobody")
        self.phases = []
        self.notifications = []
        self.now = 1_000_000
        self.updater = Updater(self.config, progress=self.phases.append,
                               notify=lambda *args: self.notifications.append(args), clock=lambda: self.now)
        nix = self.bin / "nix"
        nix.write_text(f"#!{sys.executable}\n" + FAKE_NIX)
        nix.chmod(0o700)
        self.environment = patch.dict(os.environ, {
            "PATH": f"{self.bin}:{os.environ['PATH']}",
            "GIT_CONFIG_NOSYSTEM": "1", "GIT_CONFIG_GLOBAL": os.devnull,
            "GIT_AUTHOR_NAME": "Test", "GIT_AUTHOR_EMAIL": "test@example.invalid",
            "GIT_COMMITTER_NAME": "Test", "GIT_COMMITTER_EMAIL": "test@example.invalid",
        })
        self.environment.start()
        self.addCleanup(self.environment.stop)
        write_json(self.root / "scenario.json", {})
        write_json(self.flake / "flake.lock", BASE_LOCK)
        (self.flake / "source").write_text("committed source")
        self.git("init", "--quiet", "--template=")
        self.git("add", ".")
        self.git("-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "baseline")
        self.revision = self.git("rev-parse", "HEAD").strip()
        (self.state / "current").symlink_to(self.root / "old-profile")

    def git(self, *args):
        return subprocess.check_output(["git", "-C", str(self.flake), *args], text=True)

    def calls(self):
        path = self.root / "calls"
        return [json.loads(line) for line in path.read_text().splitlines()] if path.exists() else []

    def cached_lock(self, node="fast", revision="fast-cached"):
        lock = copy.deepcopy(BASE_LOCK)
        lock["nodes"][node]["locked"]["rev"] = revision
        write_json(self.state / "flake.lock", lock)
        return lock

    def test_lock_comparison_allows_only_the_managed_node(self):
        self.cached_lock()
        self.assertTrue(locks_match_except_managed_input(self.state / "flake.lock", self.flake / "flake.lock"))
        for node in ("stable", "local"):
            self.cached_lock(node, "changed")
            self.assertFalse(locks_match_except_managed_input(self.state / "flake.lock", self.flake / "flake.lock"))

    def test_lock_comparison_handles_renamed_managed_node(self):
        lock = self.cached_lock()
        lock["nodes"]["renamed"] = lock["nodes"].pop("fast")
        lock["nodes"]["root"]["inputs"]["nixpkgs-unstable"] = "renamed"
        write_json(self.state / "flake.lock", lock)
        self.assertTrue(locks_match_except_managed_input(self.state / "flake.lock", self.flake / "flake.lock"))

    def test_incompatible_corrupt_or_aliased_cache_is_not_reused(self):
        for value in ("broken", "null", "[]", "{}"):
            (self.state / "flake.lock").write_text(value)
            self.assertFalse(locks_match_except_managed_input(self.state / "flake.lock", self.flake / "flake.lock"))
        lock = self.cached_lock()
        lock["nodes"]["root"]["inputs"]["nixpkgs"] = "fast"
        write_json(self.state / "flake.lock", lock)
        self.assertFalse(locks_match_except_managed_input(self.state / "flake.lock", self.flake / "flake.lock"))

    def test_update_uses_committed_source_preserves_live_files_and_stable_gc_root(self):
        (self.flake / "source").write_text("uncommitted source")
        live = (self.flake / "flake.lock").read_bytes()
        self.updater.update()
        self.assertEqual((self.root / "observed-source").read_text(), "committed source")
        self.assertEqual((self.flake / "source").read_text(), "uncommitted source")
        self.assertEqual((self.flake / "flake.lock").read_bytes(), live)
        self.assertEqual((self.state / "current").resolve(), self.root / "new-profile")
        self.assertEqual((self.state / "source-revision").read_text().strip(), self.revision)
        self.assertEqual(self.updater.timestamp("last-success"), self.now)
        self.assertEqual(self.phases, ["checking", "building", "activated"])
        self.assertEqual(len(self.calls()), 3)
        self.assertIn("--no-link", self.calls()[1])
        self.assertEqual(self.calls()[2][-2], str(self.state / "current"))
        stage = Path(self.calls()[0][4].removeprefix("path:"))
        self.assertFalse(stage.parent.exists())
        self.assertEqual(list(self.state.glob(".ai-*")), [])

    def test_independently_advanced_cache_is_carried_forward(self):
        expected = self.cached_lock()
        self.updater.update()
        self.assertEqual(json.loads((self.root / "observed-lock").read_text()), expected)

    def test_changed_unmanaged_baseline_replaces_old_cache(self):
        self.cached_lock()
        live = copy.deepcopy(BASE_LOCK)
        live["nodes"]["local"]["locked"]["rev"] = "new-local"
        write_json(self.flake / "flake.lock", live)
        self.updater.update()
        self.assertEqual(json.loads((self.root / "observed-lock").read_text()), live)

    def test_unchanged_profile_refreshes_success_without_building(self):
        self.updater.update()
        for name in ("last-stale-notification", "last-failure-notification"):
            (self.state / name).write_text("1\n")
        self.now += 60
        self.updater.update()
        self.assertEqual(len(self.calls()), 4)
        self.assertEqual(self.phases[-1], "current")
        self.assertEqual(self.updater.timestamp("last-success"), self.now)
        self.assertFalse((self.state / "last-stale-notification").exists())
        self.assertFalse((self.state / "last-failure-notification").exists())

    def test_changed_source_revision_rebuilds_even_when_lock_matches(self):
        self.updater.update()
        (self.flake / "source").write_text("new committed source")
        self.git("add", "source")
        self.git("-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "change source")
        self.updater.update()
        self.assertEqual(len(self.calls()), 6)
        self.assertEqual(self.phases[-1], "activated")

    def test_dangling_profile_link_is_rebuilt(self):
        self.updater.update()
        (self.root / "new-profile").rmdir()
        self.updater.update()
        self.assertEqual(len(self.calls()), 6)

    def test_failures_keep_profile_and_success_metadata_and_cleanup_stage(self):
        self.cached_lock()
        (self.state / "source-revision").write_text("old-revision\n")
        (self.state / "last-success").write_text("123\n")
        before = {name: (self.state / name).read_bytes()
                  for name in ("flake.lock", "source-revision", "last-success")}
        for step in ("update", "extensions", "profile"):
            with self.subTest(step=step):
                write_json(self.root / "scenario.json", {"fail": step})
                self.phases.clear()
                with self.assertRaises(subprocess.CalledProcessError):
                    self.updater.update()
                self.assertEqual((self.state / "current").resolve(), self.root / "old-profile")
                self.assertEqual({name: (self.state / name).read_bytes() for name in before}, before)
                self.assertNotIn("activated", self.phases)
                stage = Path(next(call for call in reversed(self.calls()) if call[0] == "flake")[4].removeprefix("path:"))
                self.assertFalse(stage.parent.exists())
        self.assertEqual(len(self.notifications), 1)  # Failure notifications are throttled.

    def test_extension_failure_never_attempts_profile_build(self):
        write_json(self.root / "scenario.json", {"fail": "extensions"})
        with self.assertRaises(subprocess.CalledProcessError):
            self.updater.update()
        self.assertEqual(len(self.calls()), 2)
        self.assertFalse(any("--out-link" in call for call in self.calls()))

    def test_legacy_lock_contention_skips_without_running_commands(self):
        with exclusive(self.state / "update.lock") as acquired:
            self.assertTrue(acquired)
            self.updater.update()
        self.assertEqual(self.phases, ["skipped"])
        self.assertEqual(self.calls(), [])
        self.assertEqual(self.notifications, [])
        self.assertFalse((self.state / "last-success").exists())

    def test_symlink_lock_is_rejected_without_truncating_target(self):
        target = self.root / "do-not-touch"
        target.write_text("keep")
        (self.state / "update.lock").symlink_to(target)
        with self.assertRaises(OSError):
            self.updater.update()
        self.assertEqual(target.read_text(), "keep")
        self.assertEqual(self.calls(), [])

    def test_freshness_before_first_run_and_notification_throttle(self):
        self.updater.check_stale()
        self.updater.check_stale()
        self.assertEqual(self.phases, ["stale", "stale"])
        self.assertEqual(len(self.notifications), 1)
        self.now += self.config.notify_interval
        self.updater.check_stale()
        self.assertEqual(len(self.notifications), 2)
        self.assertEqual(self.calls(), [])

    def test_freshness_boundary_invalid_and_future_timestamps(self):
        for age, phase in ((0, "current"), (self.config.stale_seconds - 1, "current"),
                           (self.config.stale_seconds, "stale"), (-1, "stale")):
            (self.state / "last-success").write_text(str(self.now - age))
            self.updater.check_stale()
            self.assertEqual(self.phases[-1], phase)
        (self.state / "last-success").write_text("not-a-time")
        self.updater.check_stale()
        self.assertEqual(self.phases[-1], "stale")
        self.assertEqual(self.calls(), [])

    def test_clock_rollback_does_not_suppress_notification(self):
        (self.state / "last-stale-notification").write_text(str(self.now + 60))
        self.updater.check_stale()
        self.assertEqual(len(self.notifications), 1)

    def test_no_desktop_login_is_best_effort(self):
        with patch("ai_tools.pwd.getpwnam", side_effect=KeyError), patch("ai_tools.subprocess.run") as run:
            ai_tools.notify_desktop("missing", "title", "body")
        run.assert_not_called()

    def test_failed_atomic_write_preserves_previous_file_and_cleans_temporary(self):
        path = self.state / "last-success"
        path.write_text("before")
        with patch("ai_tools.os.replace", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                atomic_write(path, b"after")
        self.assertEqual(path.read_text(), "before")
        self.assertEqual(list(self.state.glob(".ai-*")), [])
        atomic_write(path, b"after")
        self.assertEqual(path.stat().st_mode & 0o777, 0o644)

    def test_metadata_failure_does_not_claim_success_and_next_run_recovers(self):
        original = ai_tools.atomic_write

        def fail_revision(path, data):
            if path.name == "source-revision":
                raise OSError("disk full")
            original(path, data)

        with patch("ai_tools.atomic_write", side_effect=fail_revision):
            with self.assertRaises(OSError):
                self.updater.update()
        self.assertFalse((self.state / "last-success").exists())
        self.assertNotIn("activated", self.phases)
        # Nix's profile commit has already happened; a metadata failure does not
        # undo its GC root. An incomplete metadata pair forces a checked retry.
        self.assertEqual((self.state / "current").resolve(), self.root / "new-profile")
        self.updater.update()
        self.assertEqual(len(self.calls()), 6)
        self.assertEqual(self.phases[-1], "activated")

    def test_archive_rejects_symlink_escape(self):
        (self.flake / "escape").symlink_to(self.root)
        self.git("add", "escape")
        self.git("-c", "commit.gpgsign=false", "commit", "--quiet", "-m", "unsafe symlink")
        with self.assertRaises(ai_tools.tarfile.TarError):
            self.updater.update()
        self.assertEqual(self.calls(), [])

    def native_engine(self):
        source = Path(ai_tools.__file__).parent
        config = self.root / "config.json"
        write_json(config, asdict(self.config))
        engine = self.bin / "native-ai"
        engine.write_text(f"#!{sys.executable}\n"
                          f"import os,sys\nsys.path.insert(0, {str(source)!r})\nimport ai_tools\n"
                          # Only the root guard and notification delivery are
                          # substituted. The entire native CLI/update path runs.
                          "ai_tools.os.geteuid = lambda: 0\n"
                          f"os.environ['AI_TOOLS_CONFIG'] = {str(config)!r}\n"
                          "raise SystemExit(ai_tools.main())\n")
        engine.chmod(0o700)
        # Notifications need not be delivered; runtime probing must find tools.
        for command in ("runuser", "notify-send"):
            stub = self.bin / command
            stub.write_text(f"#!{sys.executable}\nraise SystemExit(0)\n")
            stub.chmod(0o700)
        return str(engine)

    def test_worker_publishes_native_activation_and_staleness(self):
        engine = self.native_engine()
        config = WorkerConfig(str(self.root), engine, engine, os.environ["PATH"])
        self.assertEqual(run_job(config, Job(Operation.AI_STALE)), 0)
        self.assertEqual(json.loads((self.root / "jobs/ai-tools-stale.json").read_text())["phase"], "stale")
        with patch.dict(os.environ, {"AI_TOOLS_CONFIG": "/untrusted/config",
                                     "AI_TOOLS_FLAKE_DIR": "/untrusted/flake",
                                     "AI_TOOLS_STATE_DIR": "/untrusted/state"}):
            self.assertEqual(run_job(config, Job(Operation.AI_UPDATE)), 0)
        status = json.loads((self.root / "jobs/ai-tools.json").read_text())
        self.assertEqual((status["status"], status["phase"]), ("completed", "activated"))

    def test_worker_reports_native_failure_without_activating(self):
        write_json(self.root / "scenario.json", {"fail": "extensions"})
        engine = self.native_engine()
        config = WorkerConfig(str(self.root), engine, engine, os.environ["PATH"])
        self.assertEqual(run_job(config, Job(Operation.AI_UPDATE)), 24)
        status = json.loads((self.root / "jobs/ai-tools.json").read_text())
        self.assertEqual((status["status"], status["phase"]), ("failed", "building"))
        self.assertEqual((self.state / "current").resolve(), self.root / "old-profile")

    def test_interruption_preserves_profile_releases_lock_and_cleans_stage(self):
        write_json(self.root / "scenario.json", {"sleep": True})
        engine = self.native_engine()
        status = Status(1, "test", "ai-update", "running", Phase.STARTING,
                        1, 1, None, None, os.getpid(), "boot", "start")
        # Signal the supervisor only once the native updater is actually building.
        # This avoids a startup-speed-dependent fixed sleep in the test.
        import threading
        import time

        def interrupt_when_building():
            for _ in range(500):
                if (self.root / "sleeping").exists():
                    os.kill(os.getpid(), signal.SIGTERM)
                    return
                time.sleep(0.01)

        thread = threading.Thread(target=interrupt_when_building)
        thread.start()
        try:
            code = supervise([engine, "update"], {"PATH": os.environ["PATH"]}, status,
                             self.root / "status.json", deadline_seconds=10, grace_seconds=2)
        finally:
            thread.join()
        self.assertTrue((self.root / "sleeping").exists())
        self.assertEqual(code, 143)
        self.assertEqual((self.state / "current").resolve(), self.root / "old-profile")
        self.assertFalse((self.state / "last-success").exists())
        stage = Path(self.calls()[0][4].removeprefix("path:"))
        self.assertFalse(stage.parent.exists())
        with exclusive(self.state / "update.lock") as acquired:
            self.assertTrue(acquired)

    def test_runtime_probe_has_no_state_or_update_effects(self):
        engine = self.native_engine()
        before = sorted(path.name for path in self.state.iterdir())
        result = subprocess.run([engine, "check-runtime"], check=False)
        self.assertEqual(result.returncode, 0)
        self.assertEqual(sorted(path.name for path in self.state.iterdir()), before)
        self.assertEqual(self.calls(), [])

    def test_configuration_rejects_relative_paths(self):
        path = self.root / "config.json"
        write_json(path, {**asdict(self.config), "state_directory": "relative"})
        with self.assertRaises(ValueError):
            Config.load(path)


if __name__ == "__main__":
    unittest.main()

import json
import os
from pathlib import Path
import signal
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
PROJECT = Path(os.environ.get("LEGACY_PROJECT_ROOT", Path(__file__).resolve().parents[2]))
from worker import Config, Job, Operation, Phase, Status, atomic_status, exclusive, run_job, supervise


class WorkerTests(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.root = Path(self.directory.name)
        self.status = Status(1, "test", "run-delayed", "running", Phase.STARTING,
                             1, 1, None, None, os.getpid(), "boot", "start")
        self.path = self.root / "status.json"

    def engine(self, body):
        path = self.root / "engine"
        path.write_text(f"#!{sys.executable}\n" + body)
        path.chmod(0o700)
        return str(path)

    def config(self, engine):
        return Config(str(self.root), engine, engine, os.defpath)

    @unittest.skipUnless(shutil.which("nix-instantiate"), "Nix evaluator unavailable")
    def test_local_build_can_inspect_the_input_graph(self):
        flake = PROJECT / "flake.nix"
        environment = {**os.environ, "NIX_REMOTE": "local",
                       "NIX_STATE_DIR": str(self.root / "nix-state"),
                       "NIX_LOG_DIR": str(self.root / "nix-log"),
                       "NIX_STORE_DIR": str(self.root / "nix-store")}
        expression = f"(import (builtins.toPath {json.dumps(str(flake))})).inputs"
        result = subprocess.check_output(["nix-instantiate", "--eval", "--strict", "--json", "--expr", expression], text=True, env=environment)
        self.assertEqual(json.loads(result), {})

    def test_helpers_do_not_signal_a_legacy_bar(self):
        helpers = PROJECT / "helpers"
        for path in helpers.glob("*.sh"):
            text = path.read_text()
            self.assertNotIn("pkill", text)
            self.assertNotIn("RTMIN+8", text)

    def test_operations_reject_arguments_and_shell_strings(self):
        for value in ["exec", "run-delayed; reboot", "ai-update --command=evil"]:
            with self.assertRaises(ValueError):
                Operation(value)
        for operation, args in [(Operation.RUN, ("evil",)), (Operation.APPROVE, ()),
                                (Operation.APPROVE, ("relative",)), (Operation.CHECK, ("now",))]:
            with self.assertRaises(ValueError):
                Job(operation, args)
        self.assertEqual(Job(Operation.APPROVE, ("/tmp/manifest",)).arguments, ("/tmp/manifest",))
        self.assertEqual(Job(Operation.CHECK).command(self.config("/trusted")), ["/trusted", "check-delayed"])

    def test_status_is_atomically_replaced_and_readable_without_temporary_files(self):
        atomic_status(self.path, self.status)
        self.assertEqual(json.loads(self.path.read_text())["status"], "running")
        self.assertEqual(self.path.stat().st_mode & 0o777, 0o644)
        self.status.status = "completed"
        atomic_status(self.path, self.status)
        self.assertEqual(json.loads(self.path.read_text())["status"], "completed")
        self.assertEqual(list(self.root.glob(".job-*")), [])

    def test_progress_is_allowlisted_drained_and_does_not_override_exit_status(self):
        engine = self.engine("import os\nos.write(int(os.environ['UPDATE_WORKER_PROGRESS_FD']), b'building\\nnot-a-phase\\nstaged\\n')\nraise SystemExit(23)\n")
        code = supervise([engine], {}, self.status, self.path)
        self.assertEqual(code, 23)
        self.assertEqual(self.status.phase, "staged")
        self.assertEqual(json.loads(self.path.read_text())["phase"], "staged")

    def test_deadline_allows_helper_rollback_before_publishing_interruption(self):
        marker = self.root / "rolled-back"
        engine = self.engine(f"import signal,time\nfrom pathlib import Path\ndef stop(*args):\n Path({str(marker)!r}).write_text('rollback')\n raise SystemExit(143)\nsignal.signal(signal.SIGTERM, stop)\ntime.sleep(60)\n")
        code = supervise([engine], {}, self.status, self.path, deadline_seconds=0.3, grace_seconds=2)
        self.assertEqual(code, 143)
        self.assertEqual(marker.read_text(), "rollback")
        self.assertNotEqual(signal.getsignal(signal.SIGTERM).__name__ if callable(signal.getsignal(signal.SIGTERM)) else "", "stop")

    def test_final_status_is_failed_not_successful_and_drops_caller_overrides(self):
        env_file = self.root / "environment.json"
        engine = self.engine(f"import os,json\nfrom pathlib import Path\nPath({str(env_file)!r}).write_text(json.dumps(dict(os.environ)))\nraise SystemExit(7)\n")
        with patch.dict(os.environ, {"NIXOS_UPDATE_STATE_DIR": "/evil", "AI_TOOLS_STATE_DIR": "/evil", "BASH_ENV": "/evil", "PYTHONPATH": "/evil"}):
            self.assertEqual(run_job(self.config(engine), Job(Operation.RUN)), 7)
        status = json.loads((self.root / "jobs/system.json").read_text())
        self.assertEqual(status["status"], "failed")
        self.assertEqual(status["exit_code"], 7)
        self.assertIsNotNone(status["finished_at"])
        environment = json.loads(env_file.read_text())
        for key in ("NIXOS_UPDATE_STATE_DIR", "AI_TOOLS_STATE_DIR", "BASH_ENV", "PYTHONPATH"):
            self.assertNotIn(key, environment)
        self.assertGreaterEqual(int(environment["UPDATE_WORKER_PROGRESS_FD"]), 100)

    def test_collision_preserves_active_status_and_approval_reports_contention(self):
        jobs = self.root / "jobs"
        jobs.mkdir()
        status = jobs / "system.json"
        status.write_text("active")
        with exclusive(jobs / "system.lock") as acquired:
            self.assertTrue(acquired)
            config = self.config("/must-not-execute")
            self.assertEqual(run_job(config, Job(Operation.RUN)), 0)
            self.assertEqual(run_job(config, Job(Operation.APPROVE, ("/tmp/manifest",))), 75)
        self.assertEqual(status.read_text(), "active")

    def test_ai_stale_and_update_share_a_lock_but_not_a_status_file(self):
        engine = self.engine("import os\nos.write(int(os.environ['UPDATE_WORKER_PROGRESS_FD']), b'stale\\n')\n")
        config = self.config(engine)
        self.assertEqual(run_job(config, Job(Operation.AI_STALE)), 0)
        self.assertEqual(json.loads((self.root / "jobs/ai-tools-stale.json").read_text())["phase"], "stale")
        with exclusive(self.root / "jobs/ai-tools.lock"):
            self.assertEqual(run_job(config, Job(Operation.AI_UPDATE)), 0)
        self.assertFalse((self.root / "jobs/ai-tools.json").exists())

    def test_status_failure_terminates_effects_instead_of_orphaning_them(self):
        marker = self.root / "stopped"
        engine = self.engine(f"import os,signal,time\nfrom pathlib import Path\ndef stop(*args):\n Path({str(marker)!r}).write_text('stopped')\n raise SystemExit(143)\nsignal.signal(signal.SIGTERM, stop)\nos.write(int(os.environ['UPDATE_WORKER_PROGRESS_FD']), b'building\\n')\ntime.sleep(60)\n")
        with patch("worker.atomic_status", side_effect=OSError("disk full")):
            with self.assertRaises(OSError):
                supervise([engine], {}, self.status, self.path, grace_seconds=2)
        self.assertEqual(marker.read_text(), "stopped")


if __name__ == "__main__":
    unittest.main()

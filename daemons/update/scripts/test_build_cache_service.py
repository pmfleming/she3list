#!/usr/bin/env python3
"""Scheduler behavior and trust boundaries; only temporary checkouts are used."""
import contextlib
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location(
    "service", Path(__file__).with_name("build-cache-service.py")
)
service = importlib.util.module_from_spec(spec)
spec.loader.exec_module(service)

class ServiceTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve() / "repo"
        self.root.mkdir()
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        self.source = self.root / "Cargo.toml"
        self.source.write_text("[workspace]\n")
        subprocess.run(["git", "-C", str(self.root), "add", "Cargo.toml"], check=True)
        self.source.write_text("[workspace]\n# uncommitted change\n")
        self.config = {"repositories": [str(self.root)], "max_gib": 4}
        self.addCleanup(patch.stopall)
        patch.dict(os.environ, dict(os.environ)).start()

    def run_service(self, config=None, dry_run=False):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            code = service.run(config or self.config, dry_run)
        return code, output.getvalue()

    def artifact(self):
        profile = self.root / "target/debug"
        (profile / "deps").mkdir(parents=True)
        (profile / ".cargo-lock").touch()
        binary = profile / "deps/binary"
        binary.write_bytes(b"x" * 32768)
        return binary

    def new_repo(self, path):
        path.mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(path)], check=True)
        return path

    def test_refuses_root_even_for_dry_run(self):
        with patch.object(service.os, "geteuid", return_value=0):
            with self.assertRaisesRegex(ValueError, "must not run as root"):
                self.run_service(dry_run=True)

    def test_root_boundaries_skip_missing_and_reject_unsafe_directories(self):
        link = self.root.parent / "link"
        link.symlink_to(self.root, target_is_directory=True)
        for key in ("repositories", "workspace_roots"):
            for path, expected in ((str(self.root / "missing"), 0), ("relative", 1), (str(link), 1)):
                with self.subTest(key=key, path=path):
                    self.assertEqual(self.run_service({key: [path], "max_gib": 4})[0], expected)
        with patch.object(service.os, "getuid", return_value=os.getuid() + 1):
            code, output = self.run_service()
        self.assertEqual(code, 1)
        self.assertIn("owned by the service user", output)

    def test_partial_failures_do_not_block_other_cleanup_scopes(self):
        not_git = self.root.parent / "not-git"
        not_git.mkdir()
        manifest = self.root / "nested/Cargo.toml"
        manifest.parent.mkdir()
        manifest.write_text("[workspace]\n")
        subprocess.run(["git", "-C", str(self.root), "add", "nested/Cargo.toml"], check=True)
        config = {**self.config, "repositories": [str(not_git), str(self.root)],
                  "workspace_roots": ["relative"], "cache_home": str(self.root.parent)}
        with patch.object(service.policy, "trim_target", side_effect=[OSError("target"), None]) as trim, \
                patch.object(service.ecosystem, "trim_shared", side_effect=OSError("shared")):
            code, output = self.run_service(config)
        self.assertEqual(code, 1)
        self.assertEqual(trim.call_count, 2)
        for scope in ("workspace", "repository", "target"):
            self.assertIn(f"failed {scope}", output)
        self.assertIn("shared cache cleanup failed", output)
        self.assertIn(f"checking {self.root}", output)

    def test_only_packaged_policy_and_immutable_runtime_inputs_are_used(self):
        script = self.root / "scripts/trim-build-cache.py"
        script.parent.mkdir()
        script.write_text("raise RuntimeError('must not execute checkout code')")
        os.environ.update({"GIT_DIR": "/missing", "GIT_WORK_TREE": "/missing",
                           "CARGO_TARGET_DIR": "/missing", "CARGO_TARGET_MAX_GIB": "0"})
        with patch.object(service.policy, "trim_target") as trim:
            self.assertEqual(self.run_service()[0], 0)
            trim.assert_called_once()
            self.assertEqual(trim.call_args.args[:2], (self.root, self.root / "target"))
        self.assertNotIn("GIT_DIR", os.environ)
        self.assertNotIn("CARGO_TARGET_DIR", os.environ)

    def test_discovery_stops_at_checkouts_and_excludes_artifacts_and_links(self):
        workspace = self.root.parent / "projects"
        (workspace / ".git").mkdir(parents=True)  # incomplete marker is not a checkout
        project = self.new_repo(workspace / "project")
        self.new_repo(project / "nested-checkout")
        for directory in (*service.DISCOVERY_EXCLUDES, ".review"):
            self.new_repo(workspace / directory / "frozen")
        (workspace / "linked-project").symlink_to(self.root, target_is_directory=True)
        self.assertEqual(service.discover_repositories(str(workspace)), ([str(project)], False))

    def test_discovery_error_reported_without_discarding_found_repos(self):
        def walk(path, **kwargs):
            kwargs["onerror"](PermissionError("fixture unreadable directory"))
            yield str(self.root), [".git"], ["Cargo.toml"]
        with patch.object(service.os, "walk", side_effect=walk):
            found, failed = service.discover_repositories(str(self.root.parent))
        self.assertEqual(found, [str(self.root)])
        self.assertTrue(failed)

    def test_dry_run_and_cleanup_preserve_source_and_review_data(self):
        binary = self.artifact()
        report = self.root / "target/analysis/report.json"
        report.parent.mkdir()
        report.write_text("important report")
        review = self.root / "target/review/frozen/src.rs"
        review.parent.mkdir(parents=True)
        review.write_text("uncommitted review change")
        (review.parent / ".git").write_text("gitdir: missing\n")
        shared = self.root.parent / ".npm/_cacache/content-v2/blob"
        shared.parent.mkdir(parents=True)
        shared.write_bytes(b"x" * 32768)
        cache_root = shared.parent.parent
        old = time.time() - 20 * 86400
        for path in [*cache_root.rglob("*"), cache_root]:
            os.utime(path, (old, old))
        self.config.update(cache_home=str(self.root.parent), retention_days=30, shared_max_gib=1)
        with patch.object(service.policy, "GIB", 1024), \
                patch.object(service.ecosystem, "active_tools", return_value=set()):
            code, output = self.run_service(dry_run=True)
            self.assertEqual(code, 0)
            self.assertIn("would remove", output)
            self.assertTrue(binary.exists())
            self.assertTrue(shared.exists())
            self.assertEqual(self.run_service()[0], 0)
            self.assertTrue(shared.exists())  # custom retention keeps a 20-day cache
            self.config.update(retention_days=14, shared_max_gib=128)
            self.assertEqual(self.run_service()[0], 0)
            self.assertTrue(shared.exists())  # custom budget keeps it under the limit
            self.config["shared_max_gib"] = 1
            self.assertEqual(self.run_service()[0], 0)
            self.assertFalse(shared.exists())
        self.assertFalse(binary.exists())
        self.assertIn("uncommitted change", self.source.read_text())
        self.assertEqual(report.read_text(), "important report")
        self.assertEqual(review.read_text(), "uncommitted review change")

if __name__ == "__main__":
    unittest.main()

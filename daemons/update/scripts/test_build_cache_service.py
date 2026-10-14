#!/usr/bin/env python3
"""Scheduler integration tests; never touch real workspace caches."""
import contextlib
import importlib.util
import io
import os
from pathlib import Path
import subprocess
import sys
import tempfile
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

    def test_refuses_root_even_for_dry_run(self):
        with patch.object(service.os, "geteuid", return_value=0):
            with self.assertRaisesRegex(ValueError, "must not run as root"):
                self.run_service(dry_run=True)

    def test_validates_budget(self):
        for limit in (-1, "4", True):
            with self.assertRaisesRegex(ValueError, "non-negative integer"):
                self.run_service({**self.config, "max_gib": limit})

    def test_disabled_does_not_inspect_repositories(self):
        with patch.object(service.policy, "git_files") as git:
            self.assertEqual(self.run_service({**self.config, "max_gib": 0})[0], 0)
            git.assert_not_called()

    def test_missing_checkout_skipped(self):
        config = {**self.config, "repositories": [str(self.root / "missing")]}
        code, output = self.run_service(config)
        self.assertEqual(code, 0)
        self.assertIn("missing repository", output)

    def test_relative_and_symlinked_repositories_rejected(self):
        link = self.root.parent / "link"
        link.symlink_to(self.root, target_is_directory=True)
        for path in ("relative", str(link)):
            code, output = self.run_service({**self.config, "repositories": [path]})
            self.assertEqual(code, 1)
            self.assertIn("non-symlinked", output)

    def test_repository_owned_by_another_user_rejected(self):
        with patch.object(service.os, "getuid", return_value=os.getuid() + 1):
            code, output = self.run_service()
        self.assertEqual(code, 1)
        self.assertIn("owned by the service user", output)

    def test_error_does_not_block_later_repositories(self):
        not_git = self.root.parent / "not-git"
        not_git.mkdir()
        config = {**self.config, "repositories": [str(not_git), str(self.root)]}
        code, output = self.run_service(config)
        self.assertEqual(code, 1)
        self.assertIn(f"checking {self.root}", output)

    def test_failed_target_does_not_block_other_targets(self):
        manifest = self.root / "nested/Cargo.toml"
        manifest.parent.mkdir()
        manifest.write_text("[workspace]\n")
        subprocess.run(["git", "-C", str(self.root), "add", "nested/Cargo.toml"], check=True)
        with patch.object(service.policy, "trim_target", side_effect=[OSError("fixture"), None]) as trim:
            code, output = self.run_service()
            self.assertEqual(trim.call_count, 2)
        self.assertEqual(code, 1)
        self.assertIn("failed target", output)

    def test_cargo_and_git_environment_overrides_ignored(self):
        os.environ.update({"GIT_DIR": "/missing", "GIT_WORK_TREE": "/missing",
                           "CARGO_TARGET_DIR": "/missing", "CARGO_TARGET_MAX_GIB": "0"})
        with patch.object(service.policy, "trim_target") as trim:
            self.assertEqual(self.run_service()[0], 0)
            trim.assert_called_once_with(
                self.root, self.root / "target", 4 * service.policy.GIB, False, {self.source}
            )
        self.assertNotIn("GIT_DIR", os.environ)

    def test_duplicate_repository_scanned_once(self):
        config = {**self.config, "repositories": [str(self.root), str(self.root)]}
        with patch.object(service.policy, "trim_target") as trim:
            self.assertEqual(self.run_service(config)[0], 0)
            trim.assert_called_once()

    def test_uses_packaged_policy_not_checkout_script(self):
        script = self.root / "scripts/trim-build-cache.py"
        script.parent.mkdir()
        script.write_text("raise RuntimeError('must not execute checkout code')")
        self.assertEqual(self.run_service()[0], 0)

    def new_repo(self, path):
        path.mkdir(parents=True)
        subprocess.run(["git", "init", "-q", str(path)], check=True)
        return path

    def test_discovers_new_repos_and_grouped_repos_on_each_run(self):
        workspace = self.root.parent / "projects"
        first = self.new_repo(workspace / "first")
        config = {"workspace_roots": [str(workspace)], "max_gib": 4}
        with patch.object(service.policy, "trim_target") as trim:
            self.assertEqual(self.run_service(config)[0], 0)
            self.assertEqual({call.args[0] for call in trim.call_args_list}, {first})
            trim.reset_mock()
            second = self.new_repo(workspace / "group/new-project")
            self.assertEqual(self.run_service(config)[0], 0)
            self.assertEqual({call.args[0] for call in trim.call_args_list}, {first, second})
        self.assertNotIn("repositories", config)  # config is not mutated

    def test_incomplete_workspace_git_marker_does_not_hide_repositories(self):
        workspace = self.root.parent / "projects"
        (workspace / ".git").mkdir(parents=True)
        repo = self.new_repo(workspace / "project")
        found, errors = service.discover_repositories(str(workspace))
        self.assertEqual(found, [str(repo)])
        self.assertFalse(errors)

    def test_discovery_excludes_artifacts_hidden_dirs_symlinks_and_nested_checkouts(self):
        workspace = self.root.parent / "projects"
        project = self.new_repo(workspace / "project")
        self.new_repo(project / "nested-checkout")
        for directory in (*service.DISCOVERY_EXCLUDES, ".review"):
            self.new_repo(workspace / directory / "frozen")
        (workspace / "linked-project").symlink_to(self.root, target_is_directory=True)
        found, errors = service.discover_repositories(str(workspace))
        self.assertEqual(found, [str(project)])
        self.assertFalse(errors)

    def test_discovers_real_linked_worktree_without_following_its_source_repo(self):
        subprocess.run([
            "git", "-C", str(self.root), "-c", "user.name=Fixture",
            "-c", "user.email=fixture@example.invalid", "-c", "commit.gpgsign=false",
            "commit", "-qm", "fixture",
        ], check=True)
        workspace = self.root.parent / "projects"
        workspace.mkdir()
        worktree = workspace / "linked"
        subprocess.run(["git", "-C", str(self.root), "worktree", "add", "--quiet",
                        "--detach", str(worktree), "HEAD"], check=True)
        self.assertTrue((worktree / ".git").is_file())
        with patch.object(service.policy, "trim_target") as trim:
            code, _ = self.run_service({"workspace_roots": [str(workspace)], "max_gib": 4})
            self.assertEqual(code, 0)
            self.assertEqual({call.args[0] for call in trim.call_args_list}, {worktree})

    def test_overlapping_workspaces_and_explicit_roots_are_deduplicated(self):
        config = {**self.config, "workspace_roots": [str(self.root.parent), str(self.root)]}
        with patch.object(service.policy, "trim_target") as trim:
            self.assertEqual(self.run_service(config)[0], 0)
            trim.assert_called_once()

    def test_bad_workspace_does_not_block_valid_workspace(self):
        config = {"workspace_roots": ["relative", str(self.root)], "max_gib": 4}
        with patch.object(service.policy, "trim_target") as trim:
            code, output = self.run_service(config)
            self.assertEqual(code, 1)
            self.assertIn("failed workspace", output)
            trim.assert_called_once()

    def test_missing_workspace_skipped_and_symlinked_workspace_refused(self):
        config = {"workspace_roots": [str(self.root / "missing")], "max_gib": 4}
        self.assertEqual(self.run_service(config)[0], 0)
        link = self.root.parent / "linked-workspace"
        link.symlink_to(self.root, target_is_directory=True)
        config["workspace_roots"] = [str(link)]
        self.assertEqual(self.run_service(config)[0], 1)

    def test_bare_repositories_are_not_traversed(self):
        workspace = self.root.parent / "projects"
        bare = workspace / "bare.git"
        bare.parent.mkdir()
        subprocess.run(["git", "init", "--bare", "-q", str(bare)], check=True)
        self.new_repo(bare / "objects/fake")
        self.assertEqual(service.discover_repositories(str(workspace)), ([], False))

    def test_disabled_budget_does_not_discover(self):
        with patch.object(service, "discover_repositories") as discover:
            self.run_service({"workspace_roots": [str(self.root)], "max_gib": 0})
            discover.assert_not_called()

    def test_workspace_type_validated(self):
        for roots in ("/tmp/projects", [42], None):
            with self.assertRaisesRegex(ValueError, "workspace_roots must be a list"):
                self.run_service({"workspace_roots": roots, "max_gib": 4})

    def test_discovery_error_reported_without_discarding_found_repos(self):
        def walk(path, **kwargs):
            kwargs["onerror"](PermissionError("fixture unreadable directory"))
            yield str(self.root), [".git"], ["Cargo.toml"]
        with patch.object(service.os, "walk", side_effect=walk):
            found, failed = service.discover_repositories(str(self.root.parent))
        self.assertEqual(found, [str(self.root)])
        self.assertTrue(failed)

    def test_ecosystem_and_shared_configuration_forwarded(self):
        config = {**self.config, "retention_days": 30,
                  "cache_home": str(self.root.parent), "shared_max_gib": 2}
        with patch.object(service.ecosystem, "trim_repository") as repo_trim, \
                patch.object(service.ecosystem, "trim_shared") as shared_trim:
            self.assertEqual(self.run_service(config, dry_run=True)[0], 0)
            repo_trim.assert_called_once_with(self.root, {self.source}, 30, True, service.policy)
            shared_trim.assert_called_once_with(self.root.parent, 2 * service.policy.GIB,
                                                30, True, service.policy)

    def test_shared_cache_errors_reported(self):
        config = {**self.config, "cache_home": str(self.root.parent)}
        with patch.object(service.ecosystem, "trim_shared", side_effect=OSError("fixture")):
            code, output = self.run_service(config)
        self.assertEqual(code, 1)
        self.assertIn("shared cache cleanup failed", output)

    def test_retention_and_shared_budget_validated(self):
        for key in ("retention_days", "shared_max_gib"):
            for value in (0, -1, True, "14"):
                with self.assertRaisesRegex(ValueError, "positive integer"):
                    self.run_service({**self.config, key: value})

    def test_dry_run_and_cleanup_preserve_source_and_review_data(self):
        binary = self.artifact()
        report = self.root / "target/analysis/report.json"
        report.parent.mkdir()
        report.write_text("important report")
        review = self.root / "target/review/frozen/src.rs"
        review.parent.mkdir(parents=True)
        review.write_text("uncommitted review change")
        (review.parent / ".git").write_text("gitdir: missing\n")
        with patch.object(service.policy, "GIB", 1024):
            code, output = self.run_service(dry_run=True)
            self.assertEqual(code, 0)
            self.assertIn("would remove", output)
            self.assertTrue(binary.exists())
            self.assertEqual(self.run_service()[0], 0)
        self.assertFalse(binary.exists())
        self.assertIn("uncommitted change", self.source.read_text())
        self.assertEqual(report.read_text(), "important report")
        self.assertEqual(review.read_text(), "uncommitted review change")


if __name__ == "__main__":
    unittest.main()

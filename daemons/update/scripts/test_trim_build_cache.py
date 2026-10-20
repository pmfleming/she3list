#!/usr/bin/env python3
"""Cargo cleanup contracts; only temporary fixture directories are modified."""
import contextlib
import fcntl
import importlib.util
import io
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True
SCRIPT = Path(__file__).with_name("trim-build-cache.py")
spec = importlib.util.spec_from_file_location("cache", SCRIPT)
cache = importlib.util.module_from_spec(spec)
spec.loader.exec_module(cache)


class CacheTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name).resolve() / "repo"
        self.root.mkdir()
        self.target = self.root / "target"
        self.target.mkdir()
        self.tracked = set()

    def file(self, path, size=16384):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(b"x" * size)
        return path

    def profile(self, base=None, name="debug"):
        profile = (base or self.target) / name
        self.file(profile / ".cargo-lock", 0)
        self.file(profile / ".fingerprint" / "hash")
        self.file(profile / "deps" / "binary")
        self.file(profile / "incremental" / "object")
        return profile

    def trim(self, limit=1, dry_run=False, target=None):
        output = io.StringIO()
        with contextlib.redirect_stdout(output):
            cache.trim_target(self.root, target or self.target, limit, dry_run, self.tracked)
        return output.getvalue()

    def test_budget_preserves_small_caches_and_prunes_incremental_before_binaries(self):
        self.assertEqual(self.trim(target=self.root / "absent"), "")
        profile = self.profile()
        self.assertEqual(self.trim(limit=cache.GIB), "")
        self.assertTrue((profile / "incremental/object").exists())
        amount = cache.disk_bytes(profile / "incremental")
        self.trim(limit=cache.disk_bytes(self.target) - amount + 4096)
        self.assertFalse((profile / "incremental").exists())
        self.assertTrue((profile / "deps/binary").exists())
        self.assertTrue((profile / ".cargo-lock").exists())

    def test_coverage_before_normal_artifacts(self):
        normal = self.profile()
        coverage = self.profile(self.target / "llvm-cov-target")
        incremental = sum(cache.disk_bytes(p / "incremental") for p in (normal, coverage))
        self.trim(limit=cache.disk_bytes(self.target) - incremental - 4096)
        self.assertFalse((coverage / "deps").exists())
        self.assertTrue((coverage / ".cargo-lock").exists())
        self.assertTrue((normal / "deps/binary").exists())

    def test_recognized_profiles_prune_artifacts_but_preserve_lock_inodes(self):
        profiles = [self.profile(name="release"),
                    self.profile(self.target / "x86_64-unknown-linux-gnu")]
        inodes = {p: (p / ".cargo-lock").stat().st_ino for p in profiles}
        self.trim()
        for profile in profiles:
            with self.subTest(profile=profile):
                self.assertEqual(list(profile.iterdir()), [profile / ".cargo-lock"])
                self.assertEqual((profile / ".cargo-lock").stat().st_ino, inodes[profile])

    def test_dry_run_preserves_artifacts_and_accounts_for_retained_hardlinks(self):
        profile = self.profile()
        binary = self.file(profile / "deps/binary", 8 * 1024 * 1024)
        os.link(binary, self.target / "report-binary")
        # Exclusions are literal paths, not du patterns; a similarly named
        # retained file must still contribute to the projected size.
        artifact = self.file(self.target / "cache[one]*?.bin", 1024 * 1024)
        self.file(self.target / "cacheoXX.bin")
        projected = cache.disk_bytes(self.target, [artifact])
        artifact.unlink()
        self.assertEqual(projected, cache.disk_bytes(self.target))
        before = {p: p.stat().st_mtime_ns for p in self.target.rglob("*")}
        output = self.trim(limit=1024 * 1024, dry_run=True)
        self.assertIn("would remove", output)
        self.assertIn("manual review", output)
        self.assertNotIn("-0.", output)
        self.assertGreaterEqual(cache.disk_bytes(self.target, [profile]), 8 * 1024 * 1024)
        self.assertEqual(before, {p: p.stat().st_mtime_ns for p in self.target.rglob("*")})

    def test_active_cargo_lock_skips_whole_target(self):
        self.profile()
        release = self.profile(name="release")
        with (release / ".cargo-lock").open("rb") as lock:
            fcntl.flock(lock, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.assertIn("active build", self.trim())
        self.assertTrue((self.target / "debug/incremental/object").exists())

    def test_sources_tracked_artifacts_reports_and_review_checkouts_are_preserved(self):
        profile = self.profile()
        report = self.file(self.target / "analysis/report.json")
        checkout = self.file(self.target / "review-current/frozen/repo/.git", 0)
        source = self.file(checkout.parent / "src/modified.rs")
        review_profile = self.profile(self.target / "review-custom-build")
        for marker in (".git", "Cargo.toml", "tracked"):
            with self.subTest(marker=marker):
                if marker == "tracked":
                    self.tracked.add(profile / "deps/binary")
                else:
                    protected = self.file(profile / "deps/source" / marker)
                self.trim()
                for path in (profile / "incremental/object", profile / "deps/binary",
                             report, checkout, source, review_profile / "deps/binary"):
                    self.assertTrue(path.exists(), str(path))
                if marker != "tracked":
                    protected.unlink()
                self.tracked.clear()

    def test_symlinks_external_targets_and_nested_repositories_are_not_followed(self):
        normal = self.profile()
        external = self.root.parent / "external"
        remote = self.profile(external)
        link = self.root / "linked-target"
        link.symlink_to(self.target, target_is_directory=True)
        nested = self.root / "nested"
        self.file(nested / ".git", 0)
        nested_profile = self.profile(nested / "target")
        for target in (link, external, nested / "target"):
            with self.subTest(target=target):
                self.assertIn("refusing", self.trim(target=target))
                for profile in (normal, remote, nested_profile):
                    self.assertTrue((profile / "deps/binary").exists())
        (self.target / "release").symlink_to(remote, target_is_directory=True)
        source = self.file(self.root / "source.txt")
        (normal / "source-link").symlink_to(source)
        self.trim()
        self.assertTrue((remote / "deps/binary").exists())
        self.assertTrue(source.exists())
        self.assertTrue((normal / "source-link").is_symlink())

    def test_unrecognized_debug_directory_preserved(self):
        source = self.file(self.target / "debug/source.txt")
        self.trim()
        self.assertTrue(source.exists())

    def test_target_discovery_respects_manifests_and_repository_relative_override(self):
        tracked = {self.root / "Cargo.toml", self.root / "rust/search/Cargo.toml"}
        with patch.dict(os.environ, {}, clear=True):
            self.assertEqual(set(cache.target_paths(self.root, tracked)), {
                self.target, self.root / "rust/search/target",
            })
        with patch.dict(os.environ, {"CARGO_TARGET_DIR": "build-cache"}):
            self.assertEqual(cache.target_paths(self.root, tracked), [self.root / "build-cache"])

    def test_cli_validation_and_disabled_mode(self):
        with patch.dict(os.environ, {}, clear=True):
            for value in ("-1", "abc", "1.5", ""):
                result = subprocess.run([sys.executable, str(SCRIPT), "--max-gib", value],
                                        capture_output=True)
                self.assertEqual(result.returncode, 2)
            result = subprocess.run([sys.executable, str(SCRIPT), "--max-gib", "0"],
                                    capture_output=True)
            self.assertEqual(result.returncode, 0)
            self.assertEqual(result.stdout, b"")

    def test_git_index_and_cli_from_other_working_directory(self):
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        tracked = self.file(self.root / "Cargo.toml")
        subprocess.run(["git", "-C", str(self.root), "add", "Cargo.toml"], check=True)
        # Exercise hook suppression with Git, rather than pinning its argv.
        marker = self.root / "fsmonitor-ran"
        monitor = self.root / "monitor"
        monitor.write_text(f"#!/bin/sh\ntouch '{marker}'\n")
        monitor.chmod(0o755)
        subprocess.run(["git", "-C", str(self.root), "config", "core.fsmonitor", str(monitor)], check=True)
        self.assertEqual(cache.git_files(self.root), {tracked})
        self.assertFalse(marker.exists())
        destination = self.root / "scripts/trim-build-cache.py"
        destination.parent.mkdir()
        shutil.copyfile(SCRIPT, destination)
        profile = self.profile()
        result = subprocess.run(
            [sys.executable, str(destination), "--dry-run"], cwd="/",
            env={**os.environ, "CARGO_TARGET_MAX_GIB": "4", "CARGO_TARGET_DIR": ""},
            capture_output=True,
        )
        self.assertEqual(result.returncode, 0, result.stderr)
        self.assertTrue((profile / "deps/binary").exists())


if __name__ == "__main__":
    unittest.main()

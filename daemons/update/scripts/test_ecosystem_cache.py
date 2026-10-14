#!/usr/bin/env python3
"""Multi-ecosystem cleanup tests, confined to temporary fixtures."""
import contextlib
import fcntl
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from unittest.mock import patch

sys.dont_write_bytecode = True

def load(name, filename):
    spec = importlib.util.spec_from_file_location(name, Path(__file__).with_name(filename))
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module

cache = load("ecosystem", "ecosystem-cache.py")
policy = load("policy", "trim-build-cache.py")


class EcosystemTests(unittest.TestCase):
    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.home = Path(self.temp.name).resolve()
        self.root = self.home / "repo"
        self.root.mkdir()
        subprocess.run(["git", "init", "-q", str(self.root)], check=True)
        self.tracked = set()
        self.tools = patch.object(cache, "active_tools", return_value=set()).start()
        self.addCleanup(patch.stopall)
        self.output = io.StringIO()
        self.redirect = contextlib.redirect_stdout(self.output)
        self.redirect.__enter__()
        self.addCleanup(self.redirect.__exit__, None, None, None)

    def file(self, path, contents="fixture"):
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(contents)
        return path

    def track(self, relative, contents):
        path = self.file(self.root / relative, contents)
        subprocess.run(["git", "-C", str(self.root), "add", "-f", relative], check=True)
        self.tracked.add(path)
        return path

    def age(self, path):
        old = time.time() - 30 * 86400
        for entry in [*path.rglob("*"), path]:
            os.utime(entry, (old, old), follow_symlinks=False)

    def node(self):
        self.track("package.json", json.dumps({"scripts": {"build": "tsc && vite build"}}))
        self.track(".gitignore", "dist/\n")
        artifact = self.file(self.root / "dist/app.js")
        self.age(artifact.parent)
        return artifact

    def trim(self, dry_run=False):
        cache.trim_repository(self.root, self.tracked, 14, dry_run, policy)

    def test_old_ignored_node_output_removed_without_running_scripts(self):
        artifact = self.node()
        self.trim()
        self.assertFalse(artifact.exists())
        self.assertTrue((self.root / "package.json").exists())

    def test_recent_content_preserves_entire_output(self):
        artifact = self.node()
        self.file(artifact.parent / "recent.js")
        self.trim()
        self.assertTrue(artifact.exists())

    def test_tracked_output_preserved(self):
        artifact = self.node()
        self.track("dist/app.js", "tracked")
        self.age(artifact.parent)
        self.trim()
        self.assertTrue(artifact.exists())

    def test_unignored_output_preserved(self):
        artifact = self.node()
        (self.root / ".gitignore").write_text("")
        self.trim()
        self.assertTrue(artifact.exists())

    def test_undeclared_builder_preserved(self):
        artifact = self.node()
        (self.root / "package.json").write_text('{"scripts":{"build":"echo hello"}}')
        self.trim()
        self.assertTrue(artifact.exists())

    def test_nested_git_or_manifest_protects_output(self):
        artifact = self.node()
        for marker in (".git", "Cargo.toml"):
            nested = self.file(artifact.parent / "snapshot" / marker)
            self.age(artifact.parent)
            self.trim()
            self.assertTrue(artifact.exists())
            nested.unlink()

    def test_symlink_inside_output_preserves_tree_and_external_file(self):
        artifact = self.node()
        external = self.file(self.home / "external.txt")
        (artifact.parent / "link").symlink_to(external)
        self.age(artifact.parent)
        self.trim()
        self.assertTrue(artifact.exists())
        self.assertTrue(external.exists())

    def test_active_tools_skip_output(self):
        artifact = self.node()
        self.tools.return_value = {"node"}
        self.trim()
        self.assertTrue(artifact.exists())
        self.assertIn("active node", self.output.getvalue())

    def test_new_activity_after_inventory_skips_output(self):
        artifact = self.node()
        self.tools.side_effect = [set(), {"node"}]
        self.trim()
        self.assertTrue(artifact.exists())

    def test_dry_run_changes_nothing(self):
        artifact = self.node()
        before = {p: p.stat().st_mtime_ns for p in artifact.parent.rglob("*")}
        self.trim(dry_run=True)
        self.assertEqual(before, {p: p.stat().st_mtime_ns for p in artifact.parent.rglob("*")})
        self.assertIn("would prune", self.output.getvalue())

    def test_gradle_generated_output_and_project_cache(self):
        self.track("app/build.gradle.kts", "plugins {}")
        self.track(".gitignore", "build/\n.gradle/\n")
        output = self.file(self.root / "app/build/outputs/app.apk")
        local_cache = self.file(self.root / "app/.gradle/state")
        self.age(output.parent.parent)
        self.age(local_cache.parent)
        self.trim()
        self.assertFalse(output.exists())
        self.assertFalse(local_cache.exists())

    def test_generic_build_directory_not_recognized(self):
        self.track("build.gradle", "plugins {}")
        self.track(".gitignore", "build/\n")
        source = self.file(self.root / "build/notes.txt")
        self.age(source.parent)
        self.trim()
        self.assertTrue(source.exists())

    def test_cmake_source_identity_required(self):
        self.track("CMakeLists.txt", "project(Fixture)")
        self.track(".gitignore", "build/\n")
        artifact = self.file(self.root / "build/binary")
        marker = self.file(self.root / "build/CMakeCache.txt", "CMAKE_HOME_DIRECTORY:INTERNAL=/other")
        self.age(artifact.parent)
        self.trim()
        self.assertTrue(artifact.exists())
        marker.write_text(f"CMAKE_HOME_DIRECTORY:INTERNAL={self.root}\n")
        self.age(artifact.parent)
        self.trim()
        self.assertFalse(artifact.exists())

    def test_meson_generated_output(self):
        source = self.track("meson.build", "project('fixture')")
        self.track(".gitignore", "builddir/\n")
        artifact = self.file(self.root / "builddir/binary")
        self.file(self.root / "builddir/meson-private/coredata.dat")
        self.file(self.root / "builddir/meson-info/intro-buildsystem_files.json", json.dumps([str(source)]))
        self.age(artifact.parent)
        self.trim()
        self.assertFalse(artifact.exists())

    def test_python_caches_but_not_virtualenv(self):
        self.track("src/main.py", "pass")
        self.track(".gitignore", "__pycache__/\n.pytest_cache/\n.venv/\n")
        bytecode = self.file(self.root / "src/__pycache__/main.pyc")
        pytest = self.file(self.root / ".pytest_cache/CACHEDIR.TAG")
        venv = self.file(self.root / ".venv/installed.py")
        for path in (bytecode.parent, pytest.parent, venv.parent):
            self.age(path)
        self.trim()
        self.assertFalse(bytecode.exists())
        self.assertFalse(pytest.exists())
        self.assertTrue(venv.exists())

    def test_lock_file_inode_preserved(self):
        artifact = self.node()
        lock = self.file(artifact.parent / "build.lock", "")
        self.age(artifact.parent)
        inode = lock.stat().st_ino
        self.trim()
        self.assertFalse(artifact.exists())
        self.assertEqual(lock.stat().st_ino, inode)

    def test_active_flock_preserves_cache(self):
        artifact = self.node()
        lock = self.file(artifact.parent / "build.lock", "")
        self.age(artifact.parent)
        with lock.open("r+b") as handle:
            fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
            self.trim()
        self.assertTrue(artifact.exists())

    def test_active_posix_lock_preserves_cache(self):
        artifact = self.node()
        lock = self.file(artifact.parent / "build.lock", "")
        self.age(artifact.parent)
        program = "import fcntl,sys; f=open(sys.argv[1],'r+b'); fcntl.lockf(f,fcntl.LOCK_EX); print('ready',flush=True); sys.stdin.read(1)"
        process = subprocess.Popen([sys.executable, "-c", program, str(lock)],
                                   stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True)
        try:
            self.assertEqual(process.stdout.readline().strip(), "ready")
            self.trim()
            self.assertTrue(artifact.exists())
        finally:
            process.communicate("x", timeout=5)

    def test_shared_budget_age_and_dependency_exclusions(self):
        cachefile = self.file(self.home / ".npm/_cacache/content-v2/blob", "x" * 16384)
        installed = self.file(self.home / "repo/node_modules/library/index.js")
        browser = self.file(self.home / ".cache/ms-playwright/browser")
        sdk = self.file(self.home / "Android/Sdk/tool")
        self.age(self.home / ".npm/_cacache")
        cache.trim_shared(self.home, policy.GIB, 14, False, policy)
        self.assertTrue(cachefile.exists())
        cache.trim_shared(self.home, 1, 14, True, policy)
        self.assertTrue(cachefile.exists())
        cache.trim_shared(self.home, 1, 14, False, policy)
        self.assertFalse(cachefile.exists())
        for kept in (installed, browser, sdk):
            self.assertTrue(kept.exists())

    def test_downloaded_cache_manifests_are_not_repository_sources(self):
        downloaded = self.file(self.home / ".npm/_npx/012345/package.json", "{}")
        self.age(self.home / ".npm/_npx")
        cache.trim_shared(self.home, 1, 14, False, policy)
        self.assertFalse(downloaded.exists())

    def test_shared_recent_cache_over_budget_preserved(self):
        artifact = self.file(self.home / ".gradle/caches/9.4.1/data", "x" * 16384)
        cache.trim_shared(self.home, 1, 14, False, policy)
        self.assertTrue(artifact.exists())

    def test_android_studio_local_history_preserved(self):
        studio = self.home / ".cache/Google/AndroidStudio2025.3.4"
        index = self.file(studio / "index/data")
        history = self.file(studio / "LocalHistory/important")
        self.age(studio)
        cache.trim_shared(self.home, 1, 14, False, policy)
        self.assertFalse(index.exists())
        self.assertTrue(history.exists())

    def test_rqlens_builds_pruned_but_bundled_sources_and_locks_retained(self):
        helpers = self.home / ".cache/rqlens/helpers"
        version = helpers / "0.1.0-0123456789abcdef"
        source = self.file(version / "Cargo.toml", "[package]")
        profiles = [version / "target/debug", helpers / "builds/0123456789abcdef/debug"]
        for profile in profiles:
            self.file(profile / ".cargo-lock", "")
            self.file(profile / "deps/binary")
            self.age(profile)
        cache.trim_shared(self.home, 1, 14, False, policy)
        for profile in profiles:
            self.assertFalse((profile / "deps").exists())
            self.assertTrue((profile / ".cargo-lock").exists())
        self.assertTrue(source.exists())

    def test_shared_symlink_not_followed(self):
        external = self.file(self.home / "outside/blob")
        parent = self.home / ".gradle"
        parent.mkdir()
        (parent / "caches").symlink_to(external.parent, target_is_directory=True)
        cache.trim_shared(self.home, 1, 14, False, policy)
        self.assertTrue(external.exists())

    def test_shared_home_git_checkout_preserved(self):
        subprocess.run(["git", "init", "-q", str(self.home)], check=True)
        artifact = self.file(self.home / ".npm/_cacache/content-v2/blob")
        self.age(artifact.parent.parent)
        cache.trim_shared(self.home, 1, 14, False, policy)
        self.assertTrue(artifact.exists())

    def test_inventory_errors_fail_closed(self):
        artifact = self.node()
        with patch.object(cache.os, "walk", side_effect=PermissionError("fixture")):
            with self.assertRaises(PermissionError):
                self.trim()
        self.assertTrue(artifact.exists())


class ProcessTests(unittest.TestCase):
    def test_tool_families_and_own_process_exclusion(self):
        with tempfile.TemporaryDirectory() as name:
            proc = Path(name)
            for pid, command in ((999991, "node"), (999992, "java"), (999993, "cmake"),
                                 (999994, "rqlens"), (os.getpid(), "python3")):
                entry = proc / str(pid)
                entry.mkdir()
                (entry / "status").write_text(f"Uid:\t{os.getuid()}\n")
                (entry / "cmdline").write_bytes(command.encode() + b"\0")
            self.assertEqual(cache.active_tools(proc), {"node", "gradle", "native", "rust"})

    def test_unreadable_proc_fails_closed(self):
        self.assertEqual(cache.active_tools(Path("/nonexistent-proc-fixture")), cache.FAMILIES)


if __name__ == "__main__":
    unittest.main()

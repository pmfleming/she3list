"""Conservative age-gated cleanup for non-Cargo outputs and shared caches.

Only the packaged service uses this policy. No project-defined cleanup commands
are executed. Process inspection is a best-effort shutdown guard, not a build
scheduler: callers must not deliberately start builds concurrently with cleanup.
"""
from contextlib import ExitStack
import fcntl
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import time

FAMILIES = {"node", "gradle", "native", "python", "qml", "rust"}
MANIFESTS = {"Cargo.toml", "package.json", "pyproject.toml", "setup.py",
             "build.gradle", "build.gradle.kts", "CMakeLists.txt", "meson.build"}


def active_tools(proc=Path("/proc")):
    """Conservatively skip a whole ecosystem if its tools run under this UID."""
    active = set()
    try:
        for entry in proc.iterdir():
            if not entry.name.isdigit() or int(entry.name) == os.getpid():
                continue
            try:
                status = (entry / "status").read_text()
                uid = re.search(r"^Uid:\s+(\d+)", status, re.MULTILINE)
                if not uid or int(uid[1]) != os.getuid():
                    continue
                words = (entry / "cmdline").read_bytes().split(b"\0")[:2]
                names = [Path(os.fsdecode(word)).name.lower() for word in words if word]
                for name in names:
                    if re.search(r"node|npm|npx|bun|deno|vite|webpack|esbuild|^tsc$", name):
                        active.add("node")
                    if re.search(r"java|gradle|kotlinc|studio", name):
                        active.add("gradle")
                    if re.search(r"cmake|ninja|^g?make$|meson|clang|gcc|^g\+\+$|^cc$|^c\+\+$|^ld$", name):
                        active.add("native")
                    if re.search(r"python|pytest|mypy|ruff", name):
                        active.add("python")
                    if re.search(r"qml|quickshell", name):
                        active.add("qml")
                    if re.search(r"cargo|rustc|rqlens|rust_facts|ast_hasher|rust-quality-lens", name):
                        active.add("rust")
            except (FileNotFoundError, ProcessLookupError):
                continue  # process exited during the scan
    except OSError:
        return set(FAMILIES)  # fail closed if process visibility is restricted
    return active


def ignored(root, path):
    result = subprocess.run([
        "git", "-c", "core.fsmonitor=false", "-c", "core.hooksPath=/dev/null",
        "-C", str(root), "check-ignore", "--quiet", "--", str(path.relative_to(root)) + "/",
    ], check=False)
    if result.returncode not in (0, 1):
        raise OSError(f"cannot check Git ignore status for {path}")
    return result.returncode == 0


def repository_candidates(root, tracked):
    candidates = set()
    for manifest in sorted(tracked):
        if manifest.name not in MANIFESTS and manifest.suffix != ".py":
            continue
        if manifest.resolve() != manifest or not manifest.is_file():
            continue
        source = manifest.parent
        if manifest.name == "package.json":
            try:
                package = json.loads(manifest.read_text())
                script = package.get("scripts", {}).get("build", "")
                if isinstance(script, str) and re.search(r"\b(vite|tsc|webpack|rollup|esbuild)\b", script):
                    candidates.add((source / "dist", "node"))
            except (ValueError, AttributeError):
                pass
        elif manifest.name in {"build.gradle", "build.gradle.kts"}:
            build = source / "build"
            if any((build / name).is_dir() for name in ("outputs", "intermediates", "classes", "tmp")):
                candidates.add((build, "gradle"))
            candidates.add((source / ".gradle", "gradle"))
        elif manifest.name in {"CMakeLists.txt", "meson.build"}:
            for name in ("build", "builddir", "_build"):
                build = source / name
                cache = build / "CMakeCache.txt"
                intro = build / "meson-info/intro-buildsystem_files.json"
                if cache.is_file() and cache.resolve() == cache:
                    expected = f"CMAKE_HOME_DIRECTORY:INTERNAL={source}"
                    if expected in cache.read_text(errors="replace").splitlines():
                        candidates.add((build, "native"))
                if intro.is_file() and intro.resolve() == intro and (build / "meson-private/coredata.dat").is_file():
                    try:
                        if str(manifest) in json.loads(intro.read_text()):
                            candidates.add((build, "native"))
                    except (ValueError, TypeError):
                        pass
        elif manifest.suffix == ".py":
            bytecode = source / "__pycache__"
            if bytecode.is_dir() and all(p.is_file() and p.suffix == ".pyc" for p in bytecode.iterdir()):
                candidates.add((bytecode, "python"))
    if any(p.suffix == ".py" for p in tracked):
        for name in (".pytest_cache", ".mypy_cache", ".ruff_cache"):
            if (root / name / "CACHEDIR.TAG").is_file():
                candidates.add((root / name, "python"))
    # A parent build tree owns nested build outputs; never prune/count twice.
    paths = {path for path, _ in candidates}
    return [(path, family) for path, family in sorted(candidates)
            if not any(other != path and path.is_relative_to(other) for other in paths)]


def inventory(path, root, tracked, protect_manifests=True):
    """Return files, lock files and newest write; refuse unsafe trees entirely."""
    if (not path.is_relative_to(root) or path == root or path.resolve() != path
            or not path.is_dir() or path.stat().st_uid != os.getuid()):
        return None
    if any(p == path or p.is_relative_to(path) for p in tracked):
        return None
    # Nested repository ancestors are not an extension of the owning checkout.
    if any((p / ".git").exists() for p in path.parents if p != root and p.is_relative_to(root)):
        return None
    files, locks = [], []
    newest = path.stat().st_mtime
    def fail(error):
        raise error
    for base, dirs, names in os.walk(path, followlinks=False, onerror=fail):
        if ".git" in dirs or ".git" in names or (protect_manifests and MANIFESTS.intersection(names)):
            return None
        for name in dirs + names:
            entry = Path(base, name)
            stat = entry.lstat()
            if entry.is_symlink() or stat.st_uid != os.getuid():
                return None
            newest = max(newest, stat.st_mtime)
            if name in names:
                if not entry.is_file():
                    return None
                files.append(entry)
                if name.endswith(".lock") or name == ".cargo-lock":
                    locks.append(entry)
    return files, locks, newest


def prune(path, root, tracked, family, days, dry_run, policy, protect_manifests=True):
    if family in active_tools():
        policy.log(f"active {family} tools; skipping {path}")
        return False
    data = inventory(path, root, tracked, protect_manifests)
    if data is None:
        policy.log(f"preserving unrecognized/protected cache: {path}")
        return False
    files, lock_paths, newest = data
    if newest > time.time() - days * 86400:
        return False
    with ExitStack() as locks:
        try:
            for lock in sorted(lock_paths):
                fd = os.open(lock, os.O_RDWR | os.O_NOFOLLOW)
                handle = locks.enter_context(os.fdopen(fd, "r+b"))
                # Java uses POSIX range locks; Cargo/Rust uses flock. Hold both
                # protocols and preserve the files/inodes until after cleanup.
                fcntl.flock(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.lockf(handle, fcntl.LOCK_EX | fcntl.LOCK_NB)
        except (BlockingIOError, PermissionError):
            policy.log(f"locked cache; skipping {path}")
            return False
        # Recheck age/shape after acquiring locks; no deletion on changing trees.
        if inventory(path, root, tracked, protect_manifests) != data or family in active_tools():
            policy.log(f"cache became active; skipping {path}")
            return False
        if not any(p not in lock_paths for p in files):
            return False
        policy.log(f"{'would prune' if dry_run else 'pruning'} stale {family} cache: {path}")
        if dry_run:
            return True
        # Keep root and every lock inode; remove only subtrees with no locks.
        def remove_contents(directory):
            for child in directory.iterdir():
                if child in lock_paths:
                    continue
                if child.is_dir():
                    if any(lock.is_relative_to(child) for lock in lock_paths):
                        remove_contents(child)
                    else:
                        shutil.rmtree(child)
                else:
                    child.unlink()
        remove_contents(path)
        return True


def trim_repository(root, tracked, days, dry_run, policy):
    for path, family in repository_candidates(root, tracked):
        if path.is_dir() and policy.safe_target(path, root) and ignored(root, path):
            prune(path, root, tracked, family, days, dry_run, policy)


def shared_groups(home, policy):
    """Fixed allowlist only; never SDKs, installed node_modules or browser bundles."""
    yield "node", [home / ".npm/_cacache", home / ".npm/_npx"]
    yield "node", [home / ".cache/.bun/install/cache", home / ".cache/bun", home / ".cache/node-gyp"]
    yield "gradle", [home / ".gradle/caches"]
    yield "qml", [home / ".cache/qmltestrunner/qmlcache"]
    yield "python", [home / ".cache/pip"]
    google = home / ".cache/Google"
    if google.is_dir() and google.resolve() == google:
        yield "gradle", [p / name for p in sorted(google.iterdir())
                         if re.fullmatch(r"AndroidStudio\d{4}(?:\.\d+)+", p.name)
                         for name in ("caches", "index")]
    helpers = home / ".cache/rqlens/helpers"
    if helpers.is_dir() and helpers.resolve() == helpers:
        targets = []
        builds = helpers / "builds"
        if builds.is_dir() and builds.resolve() == builds:
            targets.extend(p for p in sorted(builds.iterdir()) if re.fullmatch(r"[0-9a-f]{16}", p.name))
        targets.extend(p / "target" for p in sorted(helpers.iterdir())
                       if re.fullmatch(r"\d+\.\d+\.\d+-[0-9a-f]{16}", p.name))
        # Retain bundled manifests/sources, and use the real Cargo profile locks.
        yield "rust", [profile for target in targets if target.is_dir() and target.resolve() == target
                       for profile in policy.profiles(target)]


def trim_shared(home, limit, days, dry_run, policy):
    if (not home.is_absolute() or home.resolve() != home or not home.is_dir()
            or home.stat().st_uid != os.getuid()):
        raise ValueError("shared cache home must be an owned, non-symlinked absolute directory")
    if (home / ".git").exists() or (home / ".git").is_symlink():
        policy.log("shared cache home is a Git checkout; preserving its contents")
        return
    for family, paths in shared_groups(home, policy):
        paths = [p for p in paths if p.is_dir() and p.resolve() == p]
        sizes = {p: policy.disk_bytes(p) for p in paths}
        remaining = sum(sizes.values())
        if remaining <= limit:
            continue
        policy.log(f"shared {family} caches: {remaining / policy.GIB:.2f} GiB exceeds {limit / policy.GIB:g} GiB")
        for path in sorted(paths, key=lambda p: p.stat().st_mtime):
            if remaining <= limit:
                break
            # Download caches legitimately contain package manifests; unlike
            # repository outputs their entire allowlisted root is disposable.
            if prune(path, home, set(), family, days, dry_run, policy,
                     protect_manifests=(family == "rust")):
                # Dry-run accounting is approximate across independently linked
                # trees; actual runs remeasure rather than double-count savings.
                remaining = (max(0, remaining - sizes[path]) if dry_run
                             else sum(policy.disk_bytes(p) for p in paths))
        if remaining > limit:
            policy.log(f"shared {family} budget remains exceeded; recent, active or protected content retained")

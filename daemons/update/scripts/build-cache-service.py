#!/usr/bin/env python3
"""Finite, unprivileged cache-maintenance job for system shutdown."""
import argparse
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys

sys.dont_write_bytecode = True
spec = importlib.util.spec_from_file_location(
    "cache_policy", Path(__file__).with_name("trim-build-cache.py")
)
policy = importlib.util.module_from_spec(spec)
spec.loader.exec_module(policy)
ecosystem_spec = importlib.util.spec_from_file_location(
    "ecosystem_cache", Path(__file__).with_name("ecosystem-cache.py")
)
ecosystem = importlib.util.module_from_spec(ecosystem_spec)
ecosystem_spec.loader.exec_module(ecosystem)


# Never search generated artifacts for checkouts. In particular, review runs
# contain dirty frozen repositories beneath target/ which are not projects.
DISCOVERY_EXCLUDES = {"target", "node_modules", "build", "dist", "dist-ssr", "out", "output"}


def owned_directory(name, kind):
    path = Path(name)
    if not path.is_absolute() or path.resolve() != path:
        raise ValueError(f"{kind} must be an absolute, non-symlinked path")
    if not path.exists():
        policy.log(f"missing {kind}; skipping: {path}")
        return None
    if not path.is_dir() or path.stat().st_uid != os.getuid():
        raise ValueError(f"{kind} must be a directory owned by the service user")
    return path


def discover_repositories(name):
    workspace = owned_directory(name, "workspace")
    if workspace is None:
        return [], False
    found = []
    errors = []
    for base, directories, _ in os.walk(workspace, followlinks=False, onerror=errors.append):
        path = Path(base)
        try:
            if path.is_symlink() or path.stat().st_uid != os.getuid():
                directories.clear()
                continue
            marker = path / ".git"
            if marker.is_symlink():
                directories.clear()
                continue
            if marker.is_file() or (marker.is_dir() and (marker / "HEAD").is_file()):
                # Stop at checkout boundaries: do not inspect vendored sources,
                # submodules, or review snapshots inside an existing repository.
                found.append(str(path))
                directories.clear()
                continue
            if ((path / "HEAD").is_file() and (path / "objects").is_dir()
                    and (path / "refs").is_dir()):
                directories.clear()  # bare repository, not a working tree
                continue
            # An empty .git directory (as in ~/Projects) is not a checkout and
            # must not hide the real repositories below the workspace root.
            directories[:] = sorted(
                child for child in directories
                if not child.startswith(".") and child not in DISCOVERY_EXCLUDES
                and not (path / child).is_symlink()
            )
        except OSError as error:
            errors.append(error)
            directories.clear()
    for error in errors:
        policy.log(f"discovery error beneath {workspace}: {error}")
    policy.log(f"discovered {len(found)} repositories beneath {workspace}")
    return found, bool(errors)


def run(config, dry_run=False):
    if os.getuid() == 0 or os.geteuid() == 0:
        raise ValueError("cache maintenance must not run as root")
    limit = config["max_gib"]
    repositories = config.get("repositories", [])
    workspace_roots = config.get("workspace_roots", [])
    days = config.get("retention_days", 14)
    shared_limit = config.get("shared_max_gib", 1)
    cache_home = config.get("cache_home")
    if type(days) is not int or days < 1:
        raise ValueError("retention_days must be a positive integer")
    if type(shared_limit) is not int or shared_limit < 1:
        raise ValueError("shared_max_gib must be a positive integer")
    if cache_home is not None and not isinstance(cache_home, str):
        raise ValueError("cache_home must be an absolute directory or null")
    if type(limit) is not int or limit < 0:
        raise ValueError("max_gib must be a non-negative integer")
    for key, paths in (("repositories", repositories), ("workspace_roots", workspace_roots)):
        if not isinstance(paths, list) or not all(isinstance(p, str) for p in paths):
            raise ValueError(f"{key} must be a list of absolute paths")
    if not limit:
        policy.log("scheduled cleanup disabled (max_gib = 0)")
        return 0
    # The scheduler has immutable configuration, not the interactive shell's
    # Cargo target override or Git repository/config/environment overrides.
    for name in list(os.environ):
        if name.startswith("GIT_") or name in (
            "CARGO_TARGET_DIR", "CARGO_TARGET_MAX_GIB", "SCRATCHPAD_TARGET_MAX_GIB"
        ):
            del os.environ[name]
    failed = False
    checked = 0
    repositories = list(repositories)
    for workspace in dict.fromkeys(workspace_roots):
        try:
            discovered, errors = discover_repositories(workspace)
            repositories.extend(discovered)
            failed = failed or errors
        except (OSError, ValueError) as error:
            policy.log(f"failed workspace {workspace}: {error}")
            failed = True
    for name in dict.fromkeys(repositories):
        try:
            root = owned_directory(name, "repository")
            if root is None:
                continue
            tracked = policy.git_files(root)
            policy.log(f"checking {root}")
            checked += 1
            for target in policy.target_paths(root, tracked):
                try:
                    policy.trim_target(root, target, limit * policy.GIB, dry_run, tracked)
                except (OSError, ValueError, subprocess.CalledProcessError) as error:
                    policy.log(f"failed target {target}: {error}")
                    failed = True
            ecosystem.trim_repository(root, tracked, days, dry_run, policy)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            policy.log(f"failed repository {name}: {error}")
            failed = True
    if cache_home is not None:
        try:
            ecosystem.trim_shared(Path(cache_home), shared_limit * policy.GIB, days, dry_run, policy)
        except (OSError, ValueError, subprocess.CalledProcessError) as error:
            policy.log(f"shared cache cleanup failed: {error}")
            failed = True
    policy.log(f"checked {checked} repositories; {'errors encountered' if failed else 'complete'}")
    return int(failed)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("config", type=Path, help="immutable JSON workspace roots and cache budget")
    parser.add_argument("--dry-run", action="store_true")
    args = parser.parse_args()
    with args.config.open() as handle:
        return run(json.load(handle), args.dry_run)


if __name__ == "__main__":
    try:
        sys.exit(main())
    except (OSError, ValueError, KeyError, TypeError) as error:
        policy.log(f"scheduler stopped: {error}")
        sys.exit(1)

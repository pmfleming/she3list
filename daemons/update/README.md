# update-daemon

A dedicated **privileged, finite update worker**, scheduled by systemd rather than
another resident polling daemon. NixOS only supplies integration, trusted helper
paths and host identity. Shelllist/bar-daemon remain unprivileged status readers.

## Ownership and commands

`update-worker` accepts only these operations:

- `check-delayed [manual|auto]`, `run-delayed`, `catch-up-delayed`, `apply-delayed`
- `approve-current /absolute/successful-rebuild-manifest`
- `ai-update`, `ai-stale`
- `check-runtime` (read-only dependency probe; does not require root)

There is no arbitrary command endpoint, user-selected executable, network server
or privileged session D-Bus API. The Nix-store wrapper supplies immutable
configuration and the worker supplies a clean runtime environment; caller
`BASH_ENV`, `PYTHONPATH`, `NIXOS_UPDATE_*` and `AI_TOOLS_*` overrides do not cross
the production boundary. Python runs in isolated mode. The established
`delayed-nixos-update approve-current …` alias remains for rebuild compatibility.

The worker owns operation validation, job concurrency, bounded lifetimes,
progress publication and interruption handling. Existing tested transaction and
AI-profile algorithms have moved from `/etc/nixos/config/scripts` to private
`helpers/` in this package. They are deliberately not rewritten during this
migration: three-day quarantine, source-manifest approval, live-lock checks,
local-source snapshots, stable GC roots, next-boot-only staging and durable
rollback retain their existing implementation and regression suites.

The worker's family lock is **nonblocking**, ahead of the helpers' existing
nonblocking deployment/state locks. This cannot deadlock with rebuild holding
the deployment lock while requesting approval. Contended approval returns 75;
contended timer jobs skip without overwriting the active job's status. AI update
and stale checks share a lock, but publish distinct status files.

SIGTERM/INT and deadlines terminate the helper process group and allow up to two
minutes for cleanup/rollback before SIGKILL. Failed status writes also stop and
reap effects rather than leaving an unobserved update running. Host units use
`KillMode=mixed` and a three-minute stop deadline as a second cleanup boundary.
An interrupted persistent system transaction is recovered by the next helper
invocation, exactly as before.

## Read-only status

Atomic, fsynced JSON under `/var/lib/nixos-delayed-updates-v2/jobs/`:

- `system.json`
- `ai-tools.json`
- `ai-tools-stale.json`

Schema v1 includes job ID, operation, running/completed/failed/interrupted status,
allowlisted phase, timestamps, exit code and a generic error. Logs remain in the
existing systemd journals; potentially sensitive subprocess output is not copied
into world-readable status files. A successful job means its operation completed,
**not** that an update was installed: `blocked`, `queued`, `skipped`, `ready`,
`current`, `staged` and `activated` distinguish those outcomes.

Boot ID, PID and `/proc` start identity let readers distinguish a currently
running worker from stale status after a crash/reboot or PID reuse. The bar watches
the existing update directory; no Waybar signaling is necessary for these files.

## Tests and packaging

`python3 -m unittest discover -s tests -v` uses temporary files and fake helpers;
it does not build/install updates. The two shell regression suites also stub
Nix and system switching. Supply the host's shared helper paths when running the
system transaction suite directly:

```sh
NIXOS_DEPLOYMENT_LOCK_HELPER=/etc/nixos/config/scripts/deployment-lock.sh \
NIXOS_SOURCE_STATE_HELPER=/etc/nixos/config/scripts/rebuild-source-state.py \
bash tests/delayed-nixos-update.sh helpers/delayed-nixos-update.sh
bash tests/update-ai-tools.sh helpers/update-ai-tools.sh
```

`lib.mkPackage` takes the host's pinned `pkgs`, host/user names, manual input list,
deployment-lock helper, local-build helper and source-state verifier. Its `tests`
passthru is wired into the NixOS checks. No additional framework/nixpkgs pin is
introduced. Existing service names and timers remain stable across migration.

Commit and activate the worker and NixOS integration together. Editing source
files is not activation; do not run update jobs as a migration smoke test.

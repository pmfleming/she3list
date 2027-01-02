# Development storage

The host's Rust `storage-daemon` owns development cache cleanup. It runs with the
session. Nothing is deleted until somebody asks for it over its socket, or switches on
one of three things there: cleaning when the session ends, cleaning when space is low,
and removing old units from Cargo profiles in use. The shell has no panel for it yet.

The default budgets are 64 GiB across project caches and 8 GiB across shared
caches, with 24-hour warm protection and 14-day inactive retention. Generated
Cargo profiles in custom build directories are included. Source files, tracked
files, worktrees and active builds are preserved. Reports and unmarked logs are
measured only. Nix GC and system temporary files keep their existing policies.

`storage-daemon scan` has the running daemon measure, removes nothing, and prints what it
found.
The former per-checkout Python cleaner and legacy trim aliases are removed.
No cleanup runs on development-shell entry. See
[storage/contracts/storage.md](storage/contracts/storage.md) for safety and completed-log ownership, and
[storage/README.md](storage/README.md) for the daemon itself.

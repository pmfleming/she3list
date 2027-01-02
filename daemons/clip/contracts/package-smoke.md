# Single-service package and isolated activation contract

The production package installs exactly one user unit (`clip-daemon.service`)
and no D-Bus service: nothing starts the daemon by calling it. The unit selects the
absolute packaged executable. It uses Type=simple, private umask and a
30-second stop timeout. After an error it starts the daemon again without a limit, and waits
longer each time, from 2 to 30 seconds. It names no retired Ringboard services. There is no SDK/bootstrap requirement or second storage process.

The Rust `examples/turso_acceptance.rs --package OUT --nested` harness checks the
installed paths and starts the actual installed daemon with a **private** runtime
directory, where its socket is, and a private bus without any service.
Its isolated HOME/XDG directories contain only synthetic clipboard data. The runner
reaches the daemon only through the socket in that private directory, which is how it
knows before any mutation that it is the private one.
Every long-lived child has a separately owned process group retained until cleanup.
No production systemd manager, old history store or normal clipboard is used.

`tests/turso_acceptance.rs` checks package source wiring and real fresh-store
contracts. `tests/turso_storage.rs` exercises SQL storage invariants;
`tests/turso_faults.rs` exercises subprocess failure/recovery. The old Python
smoke service and Ringboard rollback/upgrade acceptance fixtures were deleted.

This is not a real login or hardware power-loss test. The production operator
must deliberately stop retired services, deploy matching daemon/QML units and
verify the resulting managed topology as described in `docs/installation.md`.

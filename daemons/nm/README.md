# nm-daemon

The network daemon of Shelllist: what NetworkManager knows and does, as types over a socket, and NetworkManager's agent for secrets.

```sh
nix develop
cargo test --locked -p nm-daemon
cargo test --locked -p nm-api       # the messages of its socket
nix build .#nm-daemon
```

Run these from the repository root; see [Building and testing the daemons](../README.md).

It is not a menu for people. The shell owns the pages, the questions and the forms; the daemon owns what NetworkManager does, and the rules for it.

`nm-daemon daemon` serves `$XDG_RUNTIME_DIR/nm-daemon.sock`, and that is its only door for callers: no D-Bus interface and no lines of JSON. On the system bus it speaks to NetworkManager and systemd-resolved, and NetworkManager asks it there for secrets.

The messages of the socket are the crate [`nm-api`](../../api/README.md) in `api/nm`; its tables `wifi`, `network` and `operations` name every method and stream. Its own text says where each secret travels and how a person is asked for one. [What the daemon does on its socket](docs/socket.md) says what comes of each. The daemon is a library, `nm_daemon::run(config, stop)`, and `Config::from_environment()` the one place that reads its folders from the environment; `src/main.rs` adds the command line, logging and signals.

After an error, such as a lost system bus, the unit `nm-daemon.service` starts the daemon again. It never gives up, and waits longer each time, from 2 to 30 seconds ([how](../README.md#when-a-daemon-ends-with-an-error)).

## Programs

These run in processes of their own:

| Program | Runs as | Why it is not in the daemon |
|---|---|---|
| `nm-daemon daemon` | the user | it is the daemon |
| `nm-daemon <command>` | the user | it asks the daemon, and does the work itself when there is none |
| `nm-cast-policy` | root with only `CAP_NET_ADMIN` | it changes the firewall |
| `nm-portal-launch` | the user, in a unit of its own | the browser must outlive the daemon |
| `nm-credential-migrate` | the user, by hand | it reads the keyring, which the daemon never does |

None of them but the commands speaks over the socket. `nm-cast-policy` is [a service on the system bus](docs/mdns-discovery.md) that the daemon calls. `nm-portal-launch` [opens a sign-in page](docs/portal-launcher.md) in the user's default browser after the shell has taken it with `network.portalClaim`, prints what became of it in one word, and never tries again.

## The socket

The daemon listens on `$XDG_RUNTIME_DIR/nm-daemon.sock` and speaks the frames of the framework, see [how both sides behave](../../framework/contracts/socket-connection.md). The folder and the socket must be private (`0700`), and a caller must have the same user id. If it cannot listen, the daemon ends. A second daemon ends too, before it has touched anything.

Both ends are the same build. Another one is turned away at the opening, before anything is asked. The daemon does not start by being called, also not over D-Bus: who finds nobody there is told so. `nm-daemon.service` starts it.

The socket is there before the daemon has reached NetworkManager. So that its file exists does not say that the daemon serves; its first answer does. Without NetworkManager it serves too, and says so: `Unavailable` on `wifi.status`, and `NoNetworkManager` for what needs it.

When a connection ends, its watches end and its unfinished operations are cancelled, a connect with the activation that it began. What was done is not undone. Another connection hears nothing of them. After a new connection, watch again; never repeat by itself what changes something.

What the daemon still reads and writes as JSON is not said between its callers and itself, and `clippy.toml` closes the crate to more of it. All of it is our own, in files that only this daemon reads, and goes with job 12, state into the store:

| What | Where |
|---|---|
| What is kept of networks and the status, and the histories `connects.jsonl` and `profile-operations.jsonl` | `cache/storage.rs` |
| The pages that were opened, `portal.json` | `portal/ledger.rs` |
| The fields of a record of the log | `log_store.rs`, `logging.rs` |

`tools/nm-upgrade-preflight.py` prints a report in JSON. It is a tool for a person before an update of NetworkManager and no part of the daemon.

## Commands

They print plain text for people; there is no output for programs. With a running daemon they ask it, and without one they do the same work themselves. `--direct` or `NM_DAEMON_DIRECT=1` leaves the daemon out. [All of them](docs/socket.md#commands).

Passwords come on stdin, with `--password-stdin` or `--passphrase-stdin`, and never as an argument. Company networks, fixed IP settings, editing a profile and showing its secret have no command: they are reached over the socket, as the Wi-Fi panel does.

`nm-daemon debug diagnose` compares what the daemon sees with `nmcli`. `nm-daemon debug logs` asks the running daemon for its log, see [daemon logs](docs/logs.md).

## Secrets

NetworkManager is the only one that keeps secrets. The daemon keeps none, and never looks into the keyring. In the messages everything secret is a `Secret`, which prints only its size, and no refusal and no line of the log has one. What a prompt, an answer and its saving mean is in [the document of the socket](docs/socket.md#secrets).

Use on a real system has gates of its own: deploy the daemon and its callers together, enter missing passwords again, and go through the [acceptance on hardware](docs/networkmanager-credential-migration.md). The old passwords of the daemon are not imported. Tests do not prove that a laptop is online before somebody logs in.

## Files

Runtime files, and the text log of other commands, are in `$XDG_RUNTIME_DIR/nm-daemon`. A reader tells a missing cache from an old, a damaged and a good one; a writer uses private files, a lock and a rename. `$XDG_STATE_HOME/nm-daemon` has the log and the histories of connects (`connects.jsonl`) and of forgotten networks (`profile-operations.jsonl`), each at most 512 KiB with three older files. `NM_DAEMON_LOG_FILE`, `NM_DAEMON_LOG` and `NM_DAEMON_STDERR_LOG` set the logging.

Values of the build are outside the sources. `build.rs` checks them and makes constants of them:

- `data/wifi-channels.csv`: the channels and frequencies of NetworkManager, and from them the bands.
- `config/timeouts.conf`: times and intervals, when a snapshot is old, and the longest time that a caller may ask for.
- `config/daemon-capacity.conf`: how much work runs and waits.
- `config/storage-policy.conf`: how much of the histories is kept.

## Packaging

The Nix package installs `share/systemd/user/nm-daemon.service` with `ExecStart=<package>/bin/nm-daemon daemon`. Enable it at `default.target` to have it from login on. There is no file for D-Bus activation.

## Validation

`src/daemon/session_tests/` talks to the whole daemon over its socket, with the types of `nm-api`: every method and stream, refusals, secrets, operations of other connections, a reader that hangs, and a connection that is lost. Each test runs the daemon in a process of its own, on a private system bus with a made-up NetworkManager. `src/command_line/tests.rs` does the reverse and plays a daemon that fails in the middle of a command. No test touches the NetworkManager, the connections or the buses of the machine. `tests/` has what needs the finished program: its arguments, its log, signals at the start, and a system bus that goes away.

The Nix checks `nm-daemon` and `nm-*` run the tests in a sandbox, and a real NetworkManager in virtual machines. There `nm-test-caller` (`tests/support/vm_caller.rs`), which is in no package, asks the daemon over its socket. Without Nix, install the pinned Rust plus `dbus-daemon`. `just coverage` demands that 40% of the lines are covered; nothing runs it for you.

A probe connects to the networks that are seen with both nm-daemon and `nmcli`, and compares:

```bash
# Lists the candidates and writes a log for you to look at. Connects to nothing.
nix run .#nm-connectParityProbe

# Disconnects you: tries each candidate with both.
nix run .#nm-connectParityProbe -- --execute --order alternate --skip-needs-secret
```

For a real hotspot, and to see where its time goes, there is the [field test of sign-in pages](docs/captive-portal-field-test.md).

See [the architecture](docs/architecture.md) for who owns what, and [PLAN.md](PLAN.md) for what is open. The [review of NetworkManager](docs/nmcli-parity.md#networkmanager-158160-review) follows its GitHub `main` up to `3f17e8ad6ab0` (December 23, 2026).

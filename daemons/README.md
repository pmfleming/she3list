# Building and testing the daemons

`framework/` and every directory here belong to one Cargo workspace, together with
the store, the user interface and the lens (see the [root README](../README.md)). The
manifest, lockfile, Rust version and Nix flake are at the repository root. Nix takes
the compiler named in `rust-toolchain.toml` from rust-overlay, not from nixpkgs.

| Directory | Imported from | Production binaries |
|---|---|---|
| `../api` | new | none: the messages of the sockets, see [its README](../api/README.md) |
| `../framework` | `daemon-framework` | `shelllist-protocol-js`, `local-build` (tools) |
| `app` | `app-daemon` | `app-daemon` |
| `bar` | `bar-daemon` | five session daemons, `bar-battery-helper`, `bar-location-daemon` |
| `bt` | `bt-daemon` | `bt-daemon`; `bt-rssi-helper`, a process of its own with `CAP_NET_ADMIN` |
| `clip` | `clip-daemon` | `clip-daemon` |
| `nm` | `nm-daemon` | `nm-daemon`, `nm-cast-policy`, `nm-portal-launch`, `nm-credential-migrate` |
| `storage` | `storage-daemon` | `storage-daemon` |
| `update` | `update-daemon` | `update-worker`, `ai-tools`, `shelllist-update-session` |

Review notes and older documents inside these directories describe the separate
repositories. Where they mention `../daemon-framework`, sibling checkouts or
`local-build develop .`, use the commands below instead. Commit identifiers in
them refer to the original repositories.

## Build one package at a time

```sh
nix develop
cargo build --release --locked -p bt-daemon
```

Always name the package. Cargo merges the features requested by every package in
one invocation, so `cargo build --workspace` can compile a daemon with features
that only another daemon asked for. The flake follows the same rule: each package
passes its own `-p` list through `framework/nix/build-rust-package.nix`.

`daemons/bar` is one package with several binaries. They were always compiled
together, and still are.

## Test

```sh
cargo test --locked -p app-daemon
(cd daemons/nm && cargo test --locked)
```

Run nm's tests from `daemons/nm`, or pass `-- --test-threads=1`. They must run
serially, and Cargo reads the setting in `daemons/nm/.cargo/config.toml` only
when it starts in that directory.

For bar, write `-p 'bar-[!a]*' -p 'bar-a[!p]*'`. The shorter `bar-*` also takes `bar-api`,
whose tests change the order of the keys in every package of the same call, see
[its README](../api/README.md).

Do not run `cargo test --workspace -- --include-ignored`. Some ignored tests use
the real user systemd manager, a compositor or hardware. The Nix builds run each
daemon's safe set, including the ignored tests it allows, in a sandbox:

```sh
nix build .#storage-daemon
nix build .#checks.x86_64-linux.framework
```

`nix flake check` also builds two NetworkManager versions and boots the `nm-*`
virtual machines. Build checks by name for everyday work.

## Nix outputs

Each `daemons/<name>/default.nix` returns packages, modules and checks. The root
flake publishes `default` as `<name>-daemon` and anything else as
`<name>-<output>`: `bt-daemon`, `clip-imageEditor`, `nixosModules.bt-rssi-helper`.
Functions keep their names under the daemon, for example `lib.update.mkPackage`.

`packages.update-daemon` is built with placeholder host settings so it can be
tested. A host compiles its own settings in through `lib.update.mkPackage`.

`nix develop` uses the stable PipeWire that bar is packaged with. `nix develop
.#bt` uses the newer BlueZ and PipeWire set that bt is packaged with, and `nix
develop .#clip` adds the desktop programs for clip's live acceptance runs.

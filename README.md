# she3list

A desktop shell for Hyprland: a GPUI user interface, the daemons behind it, and
the tools that check them. One Cargo workspace, one lock file, one Nix flake. MIT.

| Folder | What it is | Read first |
|---|---|---|
| `framework/` | What the daemons share: protocol, D-Bus transport, Hyprland client, search. | |
| `api/` | What is said on a daemon's socket, as types for the daemon and its callers. All but `bt` are on the binary socket, without JSON; of `bar` these are the five daemons of the session, and its location service stays on the bus of the system. | [api/README.md](api/README.md) |
| `daemons/` | One folder for each daemon: `app`, `bar`, `bt`, `clip`, `nm`, `storage`, `update`. | [daemons/README.md](daemons/README.md) |
| `store/` | The project database as a crate: a Turso file for each daemon, or one file that several processes share. | [store/README.md](store/README.md) |
| `ui/` | The shell, its components, the keyboard engine and the gallery. | [ui/README.md](ui/README.md) |
| `design/` | Colours, sizes, icons and the font that `ui/kit` is made from. | [design/README.md](design/README.md) |
| `lenses/tv/` | `tv`, the verification lens: contracts in the code, proofs, and a gate. | [lenses/tv/README.md](lenses/tv/README.md) |
| `proofs/` | The Lean proofs of the contracts, and the owner's signed approvals. | [proofs/README.md](proofs/README.md) |
| `docs/` | What the owner decided, and when. It outranks the other documents. | [docs/decisions.md](docs/decisions.md) |

## Where it stands

The daemons run today under an older shell written in QML; this one replaces it panel
by panel. The panels in `ui/` run on made-up daemons and do not talk to the real ones
yet. Only `x86_64-linux` is built, and you need Nix with flakes. The tests in
`ui/nested` start the Hyprland that the host has installed.

There is no hosted CI. `nix flake check`, run by hand, builds and tests the framework,
the daemons, `api/` and the user interface. It leaves out `store/`, `lenses/` and the
nested desktop, and holds only `ui/` to Clippy and `cargo fmt`. The flake also has
`nixosModules` and `homeManagerModules`; [daemons/README.md](daemons/README.md#nix-outputs)
says how they are named.

## Two rules

**Name the package.** Cargo merges the features of all packages in one call. With
`--workspace` the shell gets the daemons' tokio, and the daemons get a `serde_json`
that GPUI has set to another order of keys, which changes what they send. Everything
is built and tested with `-p`, and never a daemon together with a crate from `ui/`.

**No tokio under `ui/`.** The daemons use it, the shell does not. A test checks every
crate there, new ones too.

## Build and test

`cargo` comes from Nix. The daemons, the store and the lens use the default shell; the
user interface has its own, and `./dev` runs a command in it.

```sh
# Framework
nix develop -c cargo test --locked -p shelllist-daemon-core -p shelllist-daemon-tokio \
    -p shelllist-hyprland -p shelllist-search -p shelllist-local-build

# Daemons
nix develop -c cargo build --release --locked -p storage-daemon
nix develop -c cargo test --locked -p storage-daemon    # or bt-, clip-daemon
nix develop -c cargo test --profile store --locked -p app-daemon    # keeps its data in the store
nix develop -c sh -c 'cd daemons/nm && cargo test --locked'    # one test at a time
nix develop -c cargo test --locked -p update-worker -p shelllist-update-session \
    -p shelllist-update-status -p shelllist-update-store
nix develop -c cargo test --locked -p 'bar-[!a]*' -p 'bar-a[!p]*'    # all of bar, but not bar-api

# Socket messages: a call of its own, never together with the daemon
nix develop -c cargo test --locked -p app-api           # or bar-, bt-, clip-, nm-, storage-, update-api

# Store: a profile that optimises the engine, which is too slow otherwise
nix develop -c cargo test --profile store --locked -p store -p store-logic -p store-stress

# User interface
./dev cargo test --locked -p audio -p audio-core -p battery -p battery-core -p client \
    -p client-gpui -p frame -p gallery -p kit -p kit-core -p media -p media-core -p platform \
    -p sample -p shell -p time-weather -p time-weather-core
./dev cargo build --locked -p gallery --bins --examples
./dev cargo build --locked -p shell
nix develop .#nested -c ui/nested/run    # in a hidden Hyprland, apart from the desktop

# Lens
nix develop -c cargo test --locked -p tv -p tv-contract -p tv-contract-syntax -p tv-ledger -p tv-policy
nix develop -c cargo build --release --locked -p tv    # it reads the whole repository each time
```

As packages, with tests in a sandbox:

```sh
nix build .#shell .#gallery
nix build .#app-daemon .#bar-daemon .#bt-daemon .#clip-daemon .#nm-daemon .#storage-daemon .#update-daemon
nix build .#checks.x86_64-linux.framework
nix build .#checks.x86_64-linux.{app,bar,bt,clip,nm,storage,update}-api
nix build .#checks.x86_64-linux.ui-{format,clippy,tests,beside-daemons,client-real-daemon}
```

`nix flake check` does all of that and also boots the `nm-*` virtual machines.

## Proofs

The proof tools (Lean, Aeneas, Kani) are a flake of their own in
`lenses/tv/toolchain`, because they are large and have their own pins; `tv` builds
them when it needs them. The proofs are in `proofs/`, where `tv` finds them.

```sh
export TV_LEDGER=… TV_ALLOWED_SIGNERS=…    # see lenses/tv/README.md
nix develop -c target/release/tv scan
nix develop -c target/release/tv prove
nix develop .#everything -c target/release/tv gate
```

`tv prove` also writes the generated Lean files into `proofs/`. They are committed with
the code they were made from. Only the owner approves or retires a contract. `tv test`
and `tv gate` run the tests of every package, one after the other. They need
the shell called `everything`, which has the libraries of the daemons and of GPUI. The
first run compiles everything, which takes a while and tens of gigabytes.

## Settings that belong to the whole workspace

Cargo reads these from the root `Cargo.toml` only.

- **Profiles.** The daemons are built with Cargo's defaults, so every setting names
  one package that no daemon uses, except `store-logic`: the small rules of the store,
  which `app` uses too. `kit-core`, `store-logic` and the cores of the
  panels stop at a number that overflows, in every profile: the proofs of the first two
  assume it, and the cores are written to be proved.
- **Turso** is pinned there once, for everybody, as it is published.
- **Outside the workspace** is `lenses/tv/examples`, samples that the lens checks as
  workspaces of their own.

## Licence

MIT, see [LICENSE](LICENSE). Other people's parts and their terms: [THIRD-PARTY.md](THIRD-PARTY.md).

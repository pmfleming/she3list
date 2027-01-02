# Other people's work

The project is MIT, see [LICENSE](LICENSE). This page lists what is in the tree, or is
built into a program, under other terms. Ordinary crates are in `Cargo.lock`, each under
its own licence.

## Patches to other programs

A patch falls under the licence of the program it changes.

| Files | Program | Licence |
|---|---|---|
| `daemons/bar/packaging/geoclue/{provenance.patch,freshness.patch,provenance-test.c}` | GeoClue 2.7.2, a program of its own that the bar daemon asks for the location and does not link | GPL-2.0-or-later, stated in each file |
| `daemons/bar/packaging/hypridle/*.patch`, with our `.cpp` and `.hpp` beside them | Hypridle | BSD-3-Clause |
| `daemons/clip/packaging/satty-toolbar-layout.patch` | Satty | MPL-2.0 |
| `daemons/nm/nix/networkmanager-fix-paths.patch` | NetworkManager. The patch comes from nixpkgs (MIT) and was moved to a newer version. | GPL-2.0-or-later |

Only the GeoClue files carry a notice of their own; the Hypridle, Satty and NetworkManager files have none.

## Files taken over

| Files | From | Licence |
|---|---|---|
| `daemons/bt/vendor/dbus-tokio` | The crate `dbus-tokio` after 0.7.6, unreleased, © 2014-2018 David Henningsson and others: [the code of its commit `dabb7e06` of 21 December 2026](daemons/bt/vendor/README.md), "dbus-tokio: Wake up the resource when the socket becomes writable (#544)", unchanged. A release above 0.7.6 with this commit in it ends the carrying, and an ordinary update of the dependencies will not show it | Apache-2.0 or MIT, both beside it |
| `daemons/bar/protocols/ext-idle-notify-v1.xml` | Wayland protocol, © 2015 Martin Gräßlin, © 2022 Simon Ser | MIT, in the file |
| `daemons/bar/protocols/hyprland-lock-notify-v1.xml` | Hyprland protocol, © 2025 Maximilian Seidler | BSD-3-Clause, in the file |
| `ui/platform/protocols/hyprland-focus-grab-v1.xml` | Hyprland protocol, © 2024 outfoxxed | BSD-3-Clause, in the file |
| `ui/platform/protocols/hyprland-global-shortcuts-v1.xml` | Hyprland protocol, © 2022 Vaxry | BSD-3-Clause, in the file |
| `design/font/*.ttf` | Roboto Flex, and fixed weights cut from it | OFL-1.1, [design/font/OFL.txt](design/font/OFL.txt) |
| `design/icons/sign`: `arrow`, `cross`, `up`, `down`, `plus`, `minus` | The same lines as in Lucide and Tabler; see [design/README.md](design/README.md) | ISC and MIT |

The two files in `ui/platform/protocols` are compiled into the shell. Their notice asks
that the source keeps the copyright line, the conditions and the disclaimer, which it
does, and that a program handed out in binary form comes with the same text in its
documentation. The packages `shell` and `gallery` do not install that text yet.
`bar-daemon` installs its two protocol files under `share/licenses/bar-daemon`.

## Data built into programs

| Data | Where | Licence |
|---|---|---|
| `tzf-dist`: time zone borders made from OpenStreetMap | `bar-location-daemon`, and through `bar-daemon-core` the other programs of the `bar-daemon` package | ODbL-1.0 for the data, [notice](daemons/bar/packaging/licenses/timezone-boundaries.md) and [text](daemons/bar/packaging/licenses/ODbL-1.0.txt) |
| `webpki-roots`: Mozilla's root certificates | every program that makes TLS connections with it | CDLA-Permissive-2.0, [text](daemons/bar/packaging/licenses/CDLA-Permissive-2.0.txt) |

`bar-daemon` installs both notices under `share/licenses/bar-daemon`.

## What the licence check covers

`daemons/bar/deny.toml` is a policy for `cargo deny`. It knows crates only, not the
patches, protocols, font and icons above, and nothing in the flake runs it.

## Not settled

The four pictures in `daemons/bt/docs/anc-mode-designs-assets` come from the older shell.
Where that got them is not recorded.

# A library that is ahead of its release

`dbus-tokio/` is the code of `dbus-tokio` as it is in its own repository and not yet on crates.io:
`src/` is, byte for byte, that of the commit `dabb7e061715e3f9dffe6a5d09dfb37472b8542b` of
<https://github.com/diwic/dbus-rs>, of 21 December 2026, "dbus-tokio: Wake up the resource when
the socket becomes writable (#544)". Nothing in it is ours. It still calls itself 0.7.6, as the
last release does. It is under Apache-2.0 or MIT, and both texts are beside it. BlueR sends
everything to BlueZ through it.

That commit is the only change to the library since 0.7.6, and is in `src/connection.rs` alone. It
mends two things:

* Who sends a message wakes the task that writes to the bus. If that task was woken already and
  had not run yet, the library said that the message was not sent. It was queued all the same, and
  went out. So the daemon was told that a write had failed which BlueZ then did.
* A message that is longer than what the socket takes at once was written in part, and the rest
  waited until something came in.

`tests/bus_library.rs` has a test for each, and both fail with 0.7.6.

The manifest is that of the published 0.7.6, without its parts for the examples and the tests: it
takes the released `dbus` 0.9, as BlueR does. In the repository it takes the `dbus` beside it by
its path. So the commit cannot be named as a git source here: there would be two of `dbus`. The
test that the commit adds to the library is not run where it is, because it wants the bus of the
session; the one in `tests/bus_library.rs` does the same on a bus of its own. Left out are the
examples and the readme.

To see that nothing else is different:

```sh
git clone https://github.com/diwic/dbus-rs /tmp/dbus-rs
git -C /tmp/dbus-rs checkout dabb7e061715e3f9dffe6a5d09dfb37472b8542b
diff -r /tmp/dbus-rs/dbus-tokio/src daemons/bt/vendor/dbus-tokio/src
```

The root `Cargo.toml` puts it in place of the published one, for the whole workspace. The Nix
packages need the folder too: `framework/nix/workspace-source.nix` and
`lenses/tv/toolchain/nix/tv.nix` name it, and so does the daemon's `default.nix`.

It goes, with these lines, when a release after 0.7.6 has that commit. Nothing tells when that is:
the published one is not asked for any more, so an ordinary update of the dependencies does not
show it. Whoever updates them looks at <https://crates.io/crates/dbus-tokio> as well.

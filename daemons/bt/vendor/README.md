# A library that is changed here

`dbus-tokio/` is `dbus-tokio` 0.7.6 as it is published on crates.io (the checksum of that
package is `007688d459bc677131c063a3a77fb899526e17b7980f390b69644bdbc41fad13`, and its source
is commit `a0b95d57776a83b468fa375115cca6144f6cf777` of <https://github.com/diwic/dbus-rs>).
It is under Apache-2.0 or MIT, and both texts are beside it. BlueR sends everything to BlueZ
through it.

One line is different, in `src/connection.rs`, and has a comment there:

```diff
                 WakeStatus::Waiting { .. } => {
-                    Err(())
+                    Ok(())
                 }
```

Why: who sends a message wakes the task that writes to the bus. If that task was woken already
and has not run yet, the library says that the message was not sent. It is queued all the same,
and goes out. So the daemon was told that a write had failed which BlueZ then did. Nothing is
missing when this answers with yes: the task runs, and writes all that is queued.

`tests/bus_library.rs` fails with the library as it is published.

Left out are the examples, the manifest's parts for them and for the tests, the lockfile and the
readme. To see that nothing else is different:

```sh
diff -r ~/.cargo/registry/src/*/dbus-tokio-0.7.6 daemons/bt/vendor/dbus-tokio
```

The root `Cargo.toml` puts it in place of the published one, for the whole workspace. The Nix
packages need the folder too: `framework/nix/workspace-source.nix` and
`lenses/tv/toolchain/nix/tv.nix` name it, and so does the daemon's `default.nix`.

It goes, with these lines, when a published version has the change.

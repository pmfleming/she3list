# api

One crate for each daemon with everything that is said on its socket: requests, replies
and events as Rust types. The daemon writes with them and its callers read with them, so
a change on one side does not compile until the other follows.

**`app` is on the binary socket**, where nothing is JSON, and is the pattern for all.
[How to move a daemon there](../framework/docs/move-to-the-socket.md) has the steps. The
others still speak lines of JSON, and most of this file is about them, until the last has
moved. Nothing new begins with it.

Of the others, `clip` is the example for a daemon with large content and with replies that
are more than one field; `bar` shows it for a large protocol that is older than its
types; `nm` for one with secrets, with refusals that quote the line and column of a
mistake, and with a type for each word.

| Folder | Crate | Daemon |
|---|---|---|
| `api/app` | `app-api` | `daemons/app` |
| `api/bar` | `bar-api` | the five session daemons of `daemons/bar`, which share one protocol. 79 of 99 methods so far, see [its plan](bar/README.md) |
| `api/bt` | `bt-api` | `daemons/bt` |
| `api/clip` | `clip-api` | `daemons/clip` |
| `api/nm` | `nm-api` | `daemons/nm` |

The folder is called like the folder of the daemon, the crate `<folder>-api`. That is
also the name in the opening of the socket, and the protocol name in lines of JSON, such as
`"protocol":"clip-api"`. `api/default.nix`
finds the folders by itself and makes a check of each.

## What goes in

**In:** the parameters, results and event data; the method names with their policies and
examples; the names of the socket, streams, refusals and states; the rules for
changing a message (the crate documentation has them, see `api/app/src/lib.rs`); with lines
of JSON also the frozen contract in `test_support/`.

**Not in:** a runtime (`tokio`), a bus (`zbus`), files, databases, or anything that does
work. Calculations on a type stay in the daemon as an extension trait
(`daemons/app/src/model.rs`), so the type itself has only data. `serde` and
`shelllist-daemon-core` are enough, and with lines of JSON `serde_json` and `schemars`; the
user interface has them anyway.

## With lines of JSON

A line on the socket is an envelope that is the same for all daemons. That part is in
`shelllist-daemon-core`: `ClientMessage`, `ServerMessage`, `read_result`. What a daemon says
about its database, and the answer of a person when that is damaged, is the same for all
too: `shelllist_daemon_core::persistence`. `app` declares its two methods and the stream
([the steps](../daemons/README.md#moving-a-daemon-onto-the-store)).

**One declaration for each method.** `declare_api!` takes name, parameters, result,
policy and example, and makes from them:

* the trait `Handler`, which the daemon implements; a missing method does not compile;
* `Request::decode` and `dispatch`, for the daemon;
* a type for each method, for callers: `ClientMessage::call::<methods::Revision>(..)`
  and `read_result::<methods::Revision>(..)`;
* the registry of JSON schemas, for callers that are not Rust;
* for each method, which daemon answers it (`CallTo`), so that a connection to another one
  cannot be asked it.

**The daemon is a type.** `pub struct ClipDaemon;` with `impl Target for ClipDaemon` in `lib.rs`
says the protocol and the socket, and `daemons: [crate::ClipDaemon];` at the head of
`declare_api!` whose methods follow. A caller connects with it:
`client::Options::session(ClipDaemon)?`. When several daemons share a protocol, each has a type of its own; `api/bar` does it, and its `bar.snapshot`, which all
five answer, names all five. `ClientMessage::call` and `read_result` know no connection and
take any method; a daemon is not concerned at all.

The result of a method is the field `response_key` of the reply. When a reply says more
beside that field, such as `clipboard.history.query`, the declaration says
`whole_body: true` after `response_key`, and the result is the type of the whole body.
With it, `response_key` can be left out when the reply has no such field. New methods
should not need it.

`policy`, `stream` and `pagination` can be left out, for a method that has none; the entry in
the registry then does not have them either. `registry: json!(..)` gives the entry as it
was published by hand, and the types need no schemas.

A crate can have several tables, one for each part of the daemon that answers. `api/bar`
has one in each module, and a list of the modules in `lib.rs`.

## How the daemon is split

* `src/lib.rs` has `run(config, stop)`: the whole daemon, until `stop` is ready or it
  fails. A test or another program can call it.
* `src/config.rs` has `Config`: the paths and programs of this daemon.
  `Config::from_environment()` is the only place that reads them from the environment.
  What describes the session (bus, compositor, `PATH`) is the same for all daemons and
  is not in there.
* `src/main.rs` reads the arguments, sets up logging and the runtime, listens for
  signals and calls `run`. The signals come **before** `run`: a daemon that answers on the bus
  can be told to stop at once.
* `tests/session/in_process.rs` starts and stops the daemon without its binary.
  In `clip` and `bt` it is `tests/in_process` or `tests/in_process.rs`.

Each daemon is still a process of its own. To put two into one process, look first at
what belongs to a process and not to a daemon: the environment, signals, logging, and in
`app` the connection to Hyprland, whose loss ends `run` with an error.

`nm` is also a command-line program, and three programs stay processes of their own beside it:
one runs as root, one a person runs once, and one must outlive the daemon. `src/lib.rs` there
says which. Its test in-process is `src/daemon/in_process_tests.rs`, inside the library,
because it needs the made-up NetworkManager of the other tests.

## How to give lines of JSON their types

Only for a daemon that stays on lines of JSON for a while. `storage` and `update`, which have
no types yet, do not need it: their types can begin on the binary socket. The bytes on the
socket must not change. So:

1. **Freeze first, with the old code.** Write a test that makes one message of every
   kind (each reply, event and refusal, with all fields filled) and compares the
   exact text with a file. Record the file, commit it. Comparing `Value`s is not enough:
   that does not see the order of the keys or how a number is written.
   Keep the output of the old binary's `debug` commands too.
2. **Move the types** with `git mv`, do not write new ones. The names of the types and
   their comments are in the JSON schemas and so in the contract.
3. **Let the daemon use them** for everything it reads and writes.
4. **Compare:** the frozen text from the new crate and from the daemon, the old contract
   file, and the `debug` output byte by byte. No expected file changes. `git show --stat`
   must list them as moved with 0 lines changed.
5. **Read back:** every frozen message goes through its type and must come out the same.
   This finds fields that a type writes but does not read. In the session test, do the
   same with live replies.
   A refusal of wrong parameters is text too: `serde` puts the name of the type and the
   number of its fields into it. Freeze a call without fields and one with a list, for
   each method. A renamed type shows up there and nowhere else.
6. Split library and binary, and add the test that starts it in-process.

What `bar` taught, and other daemons will meet:

* **Record from the outside where you can.** Ask the daemon over its socket in a temporary
  directory, also with wrong parameters: the texts of refusals are the part that no
  fixture had, and the names of Rust types are in them (`expected struct Request`).
  Keep the name of the struct, and give it a better one with `pub use … as …`. Do not use
  `#[serde(expecting = "struct Request")]`: it also changes the answer to a list (`with 2 elements`).
* **The order of the checks is on the wire too.** A daemon that says "disabled" before it reads
  the parameters must still do so. `decode` comes first in `dispatch`.
* **A field with `#[serde(skip)]`** is often work of the daemon. Put it into a type of the
  daemon around the one from the crate (`Candidate` around `Preview` in `bar`).
* **Move by subject, not by kind of file,** and let the published registry take the entries
  from the crate one by one. Then every slice builds, and the frozen text checks it.
* **Parameters that are read from text** keep the line and column in their refusals with
  `Request::decode_text(name, text)`. `params_optional: true` says that empty text is no
  parameters.
* **A type with a secret has no `Debug`.** The generated `Request` does not ask for it and prints
  only the name of the method.
* **When a refusal quotes `serde` and no attribute gives its text**, write the `Deserialize` of the
  parameters by hand, as `api/bt/src/params.rs` does. The old code read the fields one by
  one, and its texts say so.
* **When `run` ends, everything ends.** Until now the end of the process did that for tasks and
  threads nobody kept. Count what is left after `run` in the in-process test
  (`daemons/bt/tests/in_process`): it finds them, and it found a leak of the daemon.
  Where a library leaves tasks of its own behind, `run` can give the daemon threads of its
  own and end them, as `daemons/bt/src/daemon/run.rs` does.
* **Is a type both a message and a file?** Then it is often closed (`deny_unknown_fields`),
  and a new field would not be read by an older caller. Say so where it is declared.

For Nix: add `api/<name>` to `members` and `files` in `daemons/<name>/default.nix`, and in
`ui/default.nix` once the user interface uses the crate.

## The order of the keys

This too is only about lines of JSON. On the wire, keys are sorted, because a `serde_json::Value` sorts them. GPUI switches on
`preserve_order` of `serde_json`, and then it does not. Cargo gives a feature to all
packages in one call, so the same crate could write another text in the user interface.

* Envelopes and events are sorted explicitly in `shelllist-daemon-core`. A daemon that
  builds JSON around it (`json!(..).to_string()`) is not covered. In `bar`, the test
  `the_daemon_is_built_without_preserve_order` fails when that would matter.
* The tests of an api crate switch the feature **on** (a dev-dependency), and one
  test fails if it is off. The tests of the daemon run **without** it. Both compare the
  same frozen file.
* Therefore never test both in one call: `cargo test -p clip-api -p clip-daemon` gives the
  feature to the daemon too, and proves less. The same goes for a pattern like `bar-*`,
  which matches `bar-api`.
* A type written directly with `serde_json::to_string` has its fields as declared, with
  or without the feature. That is not what goes on the wire.

## Tests

```sh
nix develop -c cargo test --locked -p clip-api       # one call
nix develop -c cargo test --locked -p clip-daemon    # and another
nix build .#checks.x86_64-linux.clip-api .#clip-daemon
```

In the crate (`tests/`): the exact text, the round trip, a message with fields from a
newer daemon, the example of every method, and `neutral.rs`, which reads `cargo tree` and
fails when a runtime or a bus appears. In the daemon: the frozen text again, and the
session tests over the real socket.

On the binary socket the declaration writes most of these, and there is no frozen text. What
is left for the crate is `neutral.rs` and the tests of what a message means, such as
`api/app/tests/meaning.rs`.

## The other daemons

Read from the code, not tried. In the order in which to do them:

| Daemon | How far the protocol is typed | Library | Harder than `app` because |
|---|---|---|---|
| `storage` | 5 methods. Parameters are types, replies are put together with `json!`. The model is in a module of its own. No frozen contract | yes; `service::serve(config)` already takes a configuration, but no stop signal | **It has no socket yet**, only D-Bus. The socket comes first or with it. Little else: small, a good second one |
| `update` | Two protocols: 9 methods `updates.*` that call themselves `bar-api`, on D-Bus only; and three system sockets with typed records in `shelllist-update-status` | five crates with libraries; the worker is a program that ends, not a daemon | It is not one daemon. Which protocol is meant has to be decided first. `src/encoding.rs` makes fingerprints from sorted keys and **depends on `preserve_order` being off**: never build it with the user interface. System sockets run with more rights |

Rough size, with `app` as 1: `storage` ½, `update` 1 to 2 depending on
the decision. What is left of `bar` is in [its README](bar/README.md).

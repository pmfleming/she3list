# Moving a daemon to the binary socket

A daemon leaves the lines of JSON for frames with typed bodies, and its D-Bus interface of
JSON goes in the same step. `app` was moved first. To copy from:

| What | Where |
|---|---|
| The messages | `api/app`, and the smallest whole one, `framework/crates/sample-api` |
| The daemon | `daemons/app/src/api.rs` and `daemon.rs`, and `tests/sample_daemon.rs` of `shelllist-daemon-tokio` |
| Its tests | `daemons/app/tests/session/`, with the caller in `shelllist-daemon-tokio/tests/support/peer.rs` |
| A panel | `ui/client-gpui/tests/frames.rs` |
| The shell's client against the real daemon | `ui/client/tests/real_daemon.rs` |

## In this order

1. **List the promises.** Read every frozen text, schema and fixture that will go, and write
   down what each held. The form of the JSON goes. What a method does, what it refuses and
   what it says when something is only half done stays, and needs a test on the types before
   the text is deleted.
2. **List who talks to the daemon**: other daemons, command lines, scripts, units. Search for
   the name of the socket and of the bus. They move in the same step, because nobody can
   speak to both.
3. **Make the api crate one of the socket.** `build.rs` with the one line, `on_socket!` with
   `sources: ["src"]`, `impl Daemon` in place of `impl Target`, the feature `rules` of the core
   as a development dependency, and `serde_json` and `schemars` out of `Cargo.toml`.
4. **Declare every method and stream** with `on: socket;`. Give each method its policy on
   purpose: without one it counts as an effect. What it refuses by itself is an enum without
   sentences in `refusals`. Everything with a secret in it is a `Secret<T>`.
5. **Sort the old error codes**, one after the other:

   | What was meant | Now |
   |---|---|
   | A parameter breaks a rule | `Invalid { field, rule }` |
   | The method itself says no | `Said(E)`, one word for each reason |
   | The daemon was not asked at all | `NotDone`, which the listener mostly says by itself |
   | It may have happened | `Unknown`; `Unconfirmed` when the database does not confirm a write |
   | Another program or a file failed | `Failed { ticket }`; the sentence is in the journal |

   Deep in the daemon use `refuse` and `say` of `shelllist_daemon_tokio::frames`, and
   `refusal` where the answer is written. A sentence that a panel needs becomes a word.
6. **Write the `Handler`** for the daemon, with `type Caller = Asker`, and name the tables in
   `serve_tables!`. There is no glue to write. Streams give `States`.
7. **Serve** with `FrameListener::bind` and `serve`. Delete the old listener, the D-Bus
   interface, the client commands with `--json`, the frozen texts and what made them.
8. **Move the callers** of step 2 to `BlockingCaller`, and those with a loop of their own
   to `FrameClient`.
9. **Port the session tests** to `Peer`, and add those that are listed below.
10. **Close the crate to new JSON**: copy `clippy.toml` from `daemons/app`. Every module that
    still has it gets an `#[expect]` with the program or file that dictates it. If nothing is
    left, `serde_json` leaves `Cargo.toml` and the file is not needed. What is our own and has to
    wait is a leftover: the `#[expect]` and the README name the job that it goes with.
    [`app`](../../daemons/app/README.md#the-socket) has four.
11. **Add it to Nix**: the api crate of a daemon that is called belongs to `members` and
    `files` in the `default.nix` of the caller too.
12. **Write the documents again** where they show JSON, name a code or say how to subscribe.

## Traps

**In the messages**

- `skip_serializing_if`, `flatten`, `untagged`, `tag` and `Value` do not cross. The source rules of
  `on_socket!` and the made-up values find them. Without `skip_serializing_if` a field is
  simply empty.
- A `#[serde(default)]` says nothing any more: a field that is missing is another build.
- A type that the daemon also stores as JSON is a message and a file. Say so where it is
  declared. Its names are then part of the state, and it keeps the attributes of `serde` for
  them.
- Numbers need no limit of 53 bits. That was for JavaScript.
- The limit of an answer is that of its policy and is counted in bytes of `postcard`, which
  are fewer. Test the largest page that the daemon gives, not an average one.

**In the daemon**

- **Listen for changes before you read the state, and tell of a change while you hold its
  lock.** Otherwise a change falls between the two, or two changes come in the wrong order.
- **When a connection ends, `gone` is called, and a daemon ends what was begun there.** A program
  that starts something has to stay until it hears the end. The bar did not, and
  would have cancelled what it had asked for.
- **`Stop` ends a watch and not the work.** To cancel is a method of its own.
- **Work that goes on after its answer** has `then:` and calls `asker.follow::<Method>(&part)`
  before it answers. The stream must have a state for work that is over already: it can be
  over before the watch begins.
- **Who owns an operation is a connection.** An owner that is saved in a journal means
  nothing after a restart. Somebody who asks again with the same key has another connection.
- **A watch that makes the daemon work harder** is counted by what its `States` holds, such as
  the receiver of a channel. It is dropped with the watch, whatever ended it.
- **`States` is begun anew for every slow reader.** It may not cost much.
- **With `enter` the end of the daemon waits for its work**, also when nobody waits for the
  answer any more. Without it a write can be cut off.
- **Nothing secret in a panic** or in the sentence given to `refuse`. Both reach the journal.
- **A unit of systemd that waits for the name on the bus** (`BusName=`, `Type=dbus`) does not
  start any more. A file for D-Bus activation has nothing to activate.

**In the tests**

- The folder of a socket must belong to the user and have the mode 0700.
- Every change in `src` of the core or of the api makes another build. Build the daemon again
  before a test of the client against it, or it hears `Mismatch`.
- The program in a package is wrapped, and its `PATH` begins with the real tools. A test that
  plays one of them takes the program without the wrapper, as `ui-client-real-daemon` does.
- Do not write bytes by hand, except to prove that wrong bytes are refused.

## Tests every daemon needs

With the real process, over its socket:

- every method and every stream once, with the types;
- every word of every refusal, where it can be brought about;
- a watch begins with the whole state, and a change after that comes;
- a reader that hangs: it misses events and then has the whole state, and nobody else waits;
- the longest answer fits its limit;
- work that goes on: its end is heard, it is cancelled by its method, and it ends with its
  connection;
- the daemon goes away: watches end with `Closing`, and no answer is lost.

What the declaration itself writes needs no second test: numbers, limits, and that every type
is read as it was written.

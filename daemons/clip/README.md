# clip-daemon

Rust Wayland clipboard capture, embedded **Turso 0.8.4** history, and `clip-api`
for Shelllist. One daemon owns capture, database transactions, privacy policy,
publication, image/file actions and paste targeting. **No Ringboard server, SDK,
policy IPC, fallback backend or Rust bootstrap exception remains.**

This release deliberately starts a new history at
`${XDG_DATA_HOME:-$HOME/.local/share}/clip-daemon/history/history.db`.
The histories of Ringboard and of the QML shell are not imported, but a history that an earlier
version of this daemon made is taken over at the first start; see
[the store](src/history_store/README.md#an-older-history). Production activation is separate:
see the installation and cutover notes in `docs/installation.md`. `docs/` holds
local working notes that are not tracked in git, except
[what a move to the project store takes](docs/move-to-the-project-store.md).

Everything said on the socket is a type in [`api/clip`](../../api/clip/src/lib.rs), which
also says how large messages get and how a message may change. `clip_daemon::run(config,
stop)` is the whole daemon; `src/main.rs` is the program around it, and `src/config.rs`
says which folders it uses.

## Build and test

Requires the pinned Rust toolchain. See
[Building and testing the daemons](../README.md). From this directory:

```
nix develop ../..#clip
cargo build --locked
just check
just storage-contract
just backend-regressions
just benchmark-history
just benchmark-search
just live-acceptance
just rehearse
```

The native acceptance harness creates a private HOME, runtime folder, database and nested
compositor; it never changes production services or opens normal clipboard history.
`just package-acceptance /nix/store/...-clip-daemon` additionally checks the
installed files and rehearses with the installed daemon. Both open a window on the display
they are started from. [`just rehearse`](examples/rehearse.sh) opens none: it runs the same
in a sandbox with a headless parent, and takes `--package` too.

`just check` includes formatting, strict Clippy, tests, unused dependencies and
RustSec. Advisory refresh requires network access. Native desktop checks require
Hyprland, D-Bus, wl-clipboard and the development shell. A nested test is not a
physical-device power-loss or real-login test.

## Storage and privacy

- One exclusively locked storage-owner thread, 32 queued commands and a 128 MiB
  admitted-input budget. Reads select bounded metadata pages, not full payload catalogs.
- Contents above 64 KiB are files of their own in `history.db-contents`, beside the
  database. They are private, and their names say nothing about what is in them.
- STRICT tables, foreign keys, indexed lookup/order, exact-byte deduplication,
  revision predicates and atomic retention/edit/favorite/delete/wipe transactions.
- FULL synchronous commits; acknowledgements follow COMMIT. Ambiguous commits or
  rollback failures fence storage. Shutdown drains accepted work and verifies a
  WAL checkpoint before releasing ownership.
- Default retention: 1,000 regular entries, 100 favorites, 16 MiB per entry,
  256 MiB total payload. Hard per-entry ceiling: 64 MiB, including capture and
  settings. Byte pressure can evict favorites after regular entries.
- **The limits are stored in the history** and nowhere else, with the choice whether the list
  leaves out the picture that came of an entry. A history that has lost them, or has some that
  no history can have, gets the default ones. Nothing is removed at the start then, but the
  next recorded entry removes the oldest above them; `excess` in the answer of `GetSettings` says how many
  that is, so that higher limits can be set before. After `reset-store` the new history
  has the default limits too.
- **Whether to record** is one word, `on`, `paused` or `private`, in
  `$XDG_STATE_HOME/clip-daemon/recording`. It is a file and not part of the database because it
  is the person's choice and not the history's: it must be known also when the history cannot be
  read, and hold on after a wipe, `reset-store` or a restored history. Without the file, or
  with something else in it, recording is **paused** until somebody switches it on; `load_error`
  in the answer of `GetSettings` says so if the file is there but of no use.
- Pause/private acknowledgement fences in-flight submissions. Resume skips the
  existing selection, so private-interval content is not replayed. Explicit copy,
  publication and edits remain independent of automatic capture.
- Sensitive publication advertises exclusion markers and never writes history.
  Capture rejects entire sensitive offers, including markers after MIME overflow.

### What is left after deleting

- **A wipe** makes a new, empty database, and removes the old one with its log, all content
  files, thumbnails, staged pictures and generated images, and every store that `reset-store`
  moved aside. When it has answered, nothing of
  the history is in a file of the daemon, unless it says so: if something could not be
  removed, all the rest still is, the answer is a result, and its `warning` names what is left and
  why. That may be a generated image whose folder others can write to, which has a second
  name (a hard link), or in whose place there is another file: the daemon removes only what it
  can prove to be its own. The next start tries again; a generated image
  that is less than a minute old by then goes a minute later. A store that was moved aside
  waits for the next wipe. Only one thing is not found: a generated image whose record is in
  a store that was moved aside. It stays in `Pictures/Screenshots/clipboard-history`.
  A wipe that is refused has removed nothing, unless the refusal is `Unknown` or `Failed`. Recording goes on after every wipe if it was on before.
- **A wipe that is cut off is finished by the next start.** From the moment that the history is
  empty until all the rest is done there is a file `history.db-wiping`. A start that finds it
  clears the clipboard and removes what was made from the history before it records anything.
  `reset-store` leaves that file where it is.
- **A wipe clears the clipboard too**, whichever program owns it: the daemon sets the
  selection of every seat to nothing, the compositor tells the owner, and the daemon looks
  at every seat what came of it. What the daemon held of it in memory is dropped. If something
  is left on a seat, was put back by another program, or if the compositor does not answer,
  the `warning` says which of these it is. A compositor that does not answer within three
  seconds is not asked to clear anything, so that it does not take later what was copied
  since. What is copied after the wipe is recorded as ever, and what could not be cleared is
  not recorded again when the daemon starts with it there. Not
  cleared are the primary selection (the middle mouse button), which the daemon neither
  records nor sets, and what other programs keep: text already pasted, or a clipboard manager
  with a history of its own, which may also put it back later.
- **Deleting one or some entries** takes them out of the history and removes their content
  files and thumbnails before the answer. **It does not clean the database file:** the
  engine does not overwrite what it deletes, so their text may stay there, with its preview
  and digest, until something else happens to be written over it. The same goes for what an
  entry said before it was edited, and for what the limits push out. Only a wipe leaves
  nothing. The answers to a deletion, to an edit, and to a change of the limits that
  removes entries say so, for whoever shows them to the person.
- **This clears the daemon's files, not the disk underneath.** The blocks of a removed file
  or of a shortened log are free, not overwritten, and an SSD keeps old blocks as it
  likes; so do snapshots and backups of the file system. Against that only an encrypted
  disk helps.

### A damaged history

If the history is found damaged when the daemon starts (an unknown schema, a cut off, emptied
or changed file, or a log or contents without their database; also in the layout of schema 1
or 2), nothing is deleted, replaced, moved or added, and
**the daemon runs without a history**: publishing and settings work, nothing is recorded, and
everything about the history is refused with `NoHistory::Damaged`, also a wipe.
To switch recording on or to change the limits is refused with it too, and saves nothing.
`GetSettings` has the reason in `error` in the place of the limits, who watches the history gets
`Unreadable`, and the log says it once. This stays so until the person has decided and the daemon starts again; `reset-store`
moves the damaged store aside. If the database is only busy, or the disk fails to read or
write, the daemon ends with an error, and systemd starts it again.

If the storage engine gives up on the history while the daemon runs, no request hangs: each
is refused, `GetSettings` has the place in the engine where that happened, and with the next thing to
record the daemon ends with an error, so that systemd starts it again.

systemd never gives up on it, and waits longer before each new start, from 2 to 30 seconds
([how](../README.md#when-a-daemon-ends-with-an-error)). While it waits, nothing is recorded.

What only shows later, in a part of the file that no start reads, is an error of the
request that needs it. An entry whose content file is missing or was cut short stays in the
list. It cannot be used, and only the person deletes it.

There is no lossless rollback path. A store of schema 1 or 2 is
copied into a new one of schema 3 when it is opened, and then removed.
Newly committed history must still survive ordinary restarts.

**There is no archive of a history.** Nothing writes the entries to a file, and nothing reads
one that an earlier version has written: what is in such a file is the person's own copy, in
plain text, and no wipe touches it. An archive in another form comes with the move of the
state into the store.

## Search and API

Search is a **literal piece of text** in either case, not fuzzy matching or a query
language. There is no index: the texts are read, newest first, on a thread of their own,
and in a full history of 100,000 entries a text that many of them have shows its first page
after 10 to 60 ms. The whole search, and so a text that hardly any entry has, takes about a
second. A caller has one search at a time: another text ends the one before, which is then
answered with `Superseded`, and nobody waits for it any more. A further page of the text
before ends nothing. So a window with two views needs a connection for each. Eight searches
can run at once; one more is refused as `Busy`, and may be asked again.
Pinned entries come first, then ordinary history; each group is ordered by
recency. This ordering applies before pagination to both browsing and matching
search results. Quotes, wildcards and punctuation are literal input.
There is no accent stripping or canonical Unicode normalization.

`HistorySearch` answers while the search runs: with what it has found so far, how
much it has looked at, and whether it is complete. Asking again with the same text goes on
with the same search. `HistoryQuery` always waits for the exact total.

A page of `HistoryQuery` begins at the start, after a cursor, or at an offset. A cursor is for
one question of one connection, one revision of the history and 120 seconds. Cursors
are not signed: an offset already reads any page, so they only detect staleness
and replay against another query, owner or daemon process. Pages contain at most 200 entries and queries at most 4096 bytes.
Mutations invalidate outstanding cursors.

Useful commands:

```
clip-daemon daemon
clip-daemon store-status
clip-daemon reset-store              # moves the store aside; the next wipe deletes it
clip-daemon publish --mime text/plain          # what comes on stdin
clip-daemon publish-files [--cut] PATH...
clip-daemon screenshot [--screen] [--annotate]
```

The last three ask the running daemon. They print nothing when it is done, and otherwise say
whether nothing was done or nobody knows, and end with an error.

Publication preserves
exact bytes and useful text aliases. Supported actions include copy/paste,
file copy/cut, thumbnails, favorites, bulk delete, inline edits, screenshots,
annotation cancellation, image-as-file, safe URL/file opening and confirmed wipe.
A committed edit with failed external publication is reported as partial success.

A path that is copied may have a `..` in it. An address has none, so the daemon follows the
folders first, as every program that opens the path does: after a folder that is a link, `..`
is the folder above the one that the link leads to. If the way leads nowhere, nothing is
copied. Paths need not be UTF-8, with one exception: the database engine takes only such a
path, so `XDG_DATA_HOME` must be one.

Pictures are annotated with `satty`, or with the command in `CLIP_DAEMON_IMAGE_EDITOR_COMMAND`:
one argument on each line, the program first, `{input}` and `{output}` on lines of their own. No
shell reads it, and no line is empty. With a value that is not like this the
daemon keeps to `satty`, and a warning in its log says which line is wrong.

The package includes `share/yazi/plugins/yank-to-clip-daemon.yazi/main.lua`.
Its `setup()` handler mirrors Yazi copy/cut selections through
`clip-daemon publish-files` of the same package. Package tests
exercise copy/cut, literal paths, empty selections and error reporting without touching a live
clipboard.

Generated artifact ownership/references live in SQL. Cleanup checks the private
root, inode, device and owner before unlinking; arbitrary clipboard URI targets
are never cleanup candidates.

## The socket

The daemon listens on `$XDG_RUNTIME_DIR/clip-daemon.sock` and speaks the frames of the framework, see [how both sides behave](../../framework/contracts/socket-connection.md). The folder and the socket must be private (`0700`), and a caller must have the same user id. If it cannot listen, the daemon ends. A second daemon ends too, before it has touched anything. The socket is there before the history is read, so who asks early waits for the answer.

Both ends are the same build. Another one is turned away at the opening, before anything is asked. The daemon does not start by being called, also not over D-Bus: who finds nobody there is told so. `graphical-session.target` starts `clip-daemon.service`, and nothing else does, apart from a person and the restart after an update.

When a connection ends, its watches, searches, paste sessions and edits end, its challenge to wipe is void, and its unfinished operations are cancelled: a screenshot that the person is choosing, an editor that is open. What is being written at that moment is written, also when it is the daemon that ends.

The daemon leaves within 26 seconds of being told to end, whatever hangs, and systemd would kill it after 30. It takes no more calls. A question that is still open after 3 seconds is refused as `Stopping`, and a change after 14 as `Late`: nobody knows how it ends. A copy that is being read at that moment is still recorded, if all of it comes within 13 seconds and its program does not pause for 5; nothing is taken after it. If it does not come, the log says that what was copied last is not recorded, and the daemon ends without an error. Only if the history then takes more than 2 seconds to write it, 15 in all, does the daemon end with one. After 20 seconds at the latest the history is closed, also under work that still holds it. If anything was cut off, the daemon ends with an error, and the log says what. Nothing that was written is lost, and nothing is there in half: of an edit that the compositor did not take, the new text is in the history and not on the clipboard.

A program that is ended while it gives its copy leaves a half that looks whole: nothing in the clipboard's protocol tells one from the other, and the half is recorded. That can happen at any time, and is likeliest when the session ends, because the daemon and the programs are then told to end at the same moment.

Until the copy is there, and for 3 seconds at most, those who are connected and those who still come are told at once:

| Request | While the daemon ends |
|---|---|
| `HistoryQuery`, `HistorySearch`, `GetSettings` | `Stopping` |
| `Publish`, `PublishText`, `PublishFiles`, `Screenshot`, `Interactive`, `Action`, `DeleteEntries`, `EditBegin`, `EditCommit`, `UpdateSettings` | `Stopping`, and nothing is done |
| `SetPaused` | `Stopping`, and the choice is not saved. A pause keeps out the copy that is being read, unless it is being written already |
| `WipeCommit` | `Stopping`. A daemon that ends begins no wipe: nothing is deleted, and the challenge is not used up. One that has begun is finished |
| `WipePrepare`, `HistoryRevision`, `Details`, `Thumbnail`, `SessionBegin`, `SessionHidden`, `SessionWait`, `SessionEnd`, `EditCancel`, `OperationStatus`, `CancelOperation`, `PublishSensitive` | answered as ever |
| `HistoryChanged`, `CaptureChanged`, `Operation` | begin as ever |

After that every request is told `Stopping`, and every stream ends with `Closing`. Who waited for the settings when the end began has changed nothing yet, and is told `Stopping` too.

To stop watching an operation does not end it; `CancelOperation` does, for the connection that began it. After a call without an answer nobody knows what became of it, and nothing is ever published, pasted or deleted again by itself.

| Stream | Its state |
|---|---|
| `HistoryChanged` | Which history there is, what is on the clipboard included, or that it cannot be read |
| `CaptureChanged` | Whether anything is recorded, and what was dropped last |
| `Operation` | One operation of this connection, to its end |

Each tells the whole state at the beginning and after every change. Who reads too slowly misses states, hears that it did, and gets the last one. An operation has too few states for that.

A content of 64 MiB goes through the socket in one piece, and no more: the limits are in [`api/clip`](../../api/clip/src/lib.rs), and `tests/session/payload.rs` holds them with the largest content, page and text. Contents, previews, queries and names of files are in no log and no refusal.

What the daemon still reads and writes as JSON is not said between its callers and itself, and `clippy.toml` closes the crate to more of it. Both are formats from outside, and stay:

| What | Where | Why |
|---|---|---|
| The answers of Hyprland | `session.rs` | Hyprland gives them so |
| A copied text that may be JSON, to tell its kind | `classification.rs` | other programs copy it |

Engine evidence, architecture and qualification notes live in the untracked
`docs/` directory (`turso-capabilities.md`, `adr-0004-turso-history.md`,
`turso-qualification.md`). Earlier Ringboard-era documents there are historical
records, not current installation or release instructions.

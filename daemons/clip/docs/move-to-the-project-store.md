# Moving to the project store

What it takes to replace the database of `src/history_store` with a namespace of the
[`store`](../../../store/README.md) crate. The move itself is not done. What was decided on 31
December 2026 and does not need the store is built, so the move has less to do.

In short:

1. **Search needs nothing from the store** but the entries in their order and the contents of
   some of them. There is no index any more. **Built.**
2. **Contents above 64 KiB are files** already, in a folder that can become the
   `contents()` directory of the namespace. **Built.**
3. **The history needs a namespace without snapshots**, in a file of its own like every
   namespace. A store directory of its own is not needed.
4. **Two things have to change to keep a wipe a wipe**: how everything is deleted at once, and
   how single deleted rows are erased. The second needs something the store does not
   offer. See [Deleted has to mean deleted](#deleted-has-to-mean-deleted).
5. **The daemon has to learn to run without its history.** Today it does not start.

## Today

One file, `$XDG_DATA_HOME/clip-daemon/history/history.db`, owned by this process alone
through a lock file, `synchronous=FULL`, schema version 3, and beside it the folder
`history.db-contents`. One thread does all the work on the database; 32 jobs and 128 MiB of
input may wait for it. Large contents are read, written and compared by the threads that ask.

| Table | Key | Rows | Kept |
|---|---|---|---|
| `store_meta` | `1` | one: identity, revision, sequence, and whether deleted rows are still to be erased | overwritten |
| `effective_policy` | `1` | one: is recording on, and the limits | overwritten |
| `entries` | `n`, and `id` for callers | one per entry: MIME type, kind, size, digest, preview, favorite, `recency`, whether it can be searched, the name of its content file | 1000 and 100 favorites by default; 100,000 and 10,000 at most |
| `payloads` | `n` | a content of up to 64 KiB | with its entry |
| `artifacts` | `path` | images the daemon wrote for an entry, 4096 at most | until the file is cleaned up |
| `entry_artifacts` | `entry_id, path` | which entries name such a file | with its entry |
| `inline_echoes` | `image_identity` | images it put on the clipboard itself, 4096 at most | until a wipe |

All contents together are limited to 256 MiB, a fixed number. `recency` is a counter; **no
entry has a time**.

### Queries

* **A page** without a text (`browse`): favorites first, then the newest, with `LIMIT` and `OFFSET`; the
  exact number of all entries; the current entry; the revision. Four reads that belong
  together, which one thread guarantees today.
* **One entry** (`get`, `get_prefix`, `summary`): by `id`, and refused if the revision is
  not the one the caller saw.
* **A search** (`pass`, `texts`, `found`): some entries after a given one, some contents,
  and the entries found. The revision says whether they still belong together. These are
  many short reads from a thread in the background.
* **Insert**: read the policy; look for the same content by digest, then compare the
  bytes; either move the old entry to the front or write a new one; then apply the limits.
* **Limits** (`retain`): too large, too many, too many favorites, too many bytes together.
  After every insert and every change of the limits.
* **Artifacts**: which files nobody names any more, by `source_entry_id` and `path`.

## Search

A search finds the entries that contain the text of the user **literally**, without regard to
case. No words, no ranking, no word forms, no index. `search.rs` goes through the entries in
the order of a page, on a thread of its own, reads the text of each and remembers only
whether it has the wanted one. The first page is there as soon as it is full.

Measured with `just benchmark-search`: 100,000 made-up entries with 200 MiB of contents, 97 of
them as files; release build, on a machine that was busy with other work.

| | first page | everything |
|---|---|---|
| a word in two thirds of the entries | 14 ms | 0.9 s |
| two words in 1600 entries | 60 ms | 0.9 s |
| a text only the oldest entry has, or none | 0.9 s | 0.9 s |

The daemon has 30 MiB of memory before that and at most 54 MiB during it. A debug build shows
the first page of the common word after 120 ms and needs 25 to 35 s for everything.

**For the move:** `pass`, `texts` and `found` become `query()` with a `LIMIT`. `texts` takes at
most 1 MiB or 8 ms at a time, so that a copy never waits for a search; the store has readers
beside the writer, so that may become more. The revision must be read together with each step,
or a page can mix two states.

## Large writes

| Write | When | Size of the transaction |
|---|---|---|
| **A new entry** | at every copy | the row and a content of **at most 64 KiB**. A larger one is a file, written before and outside |
| **The first pass after the limits were lowered** | settings | deletes up to all entries at once |
| **Delete many** | user, up to 5000 | one short statement for each |
| **Wipe** | user | none: a new file takes the place of the old one |
| Favorite, move to the front | user, copy again | a few hundred bytes |

So no single write is near the limits of the store, 32 MiB and 1 s. Lowering the limits can
be: 100,000 entries deleted in one transaction. Do that in steps of a few hundred.

What a copy costs with a full history, median, with the disk and without it:

| Content | on the disk | in memory |
|---|---|---|
| 1,000 bytes | 3 to 19 ms | 0.1 ms |
| 16,000 bytes | 4 to 18 ms | 0.7 ms |
| 65,000 bytes | 6 to 19 ms | 1.5 ms |
| 70,000 bytes, a file | 10 to 58 ms | 1.3 ms |

With the index, 65,000 bytes took 51 ms, of which the index was 41. A file needs three
`fsync` where a row needs one, so on a busy disk a content just above 64 KiB takes longer
than one just below. From 1 MiB on files win by far: 16 MiB took 318 ms before and take 38 ms.

### Contents as files

Built as described in [the store of today](../src/history_store/README.md#contents):

* The folder holds the content files and nothing else. `Contents::open` gets its path from
  outside and nothing else knows it, so it can be `ready.contents()`.
* A file has a random name and mode 0600. It is synced, with its folder, before the row that
  names it is written, so it needs no temporary name. A name does not tell what is inside, and
  the same content is not stored twice because the digest is looked up first.
* `match_files` makes rows and files agree at the start. With the store that has to happen
  **at every `ready` after a pause**. Rows whose file is missing are removed there; that is
  right as long as the namespace has no snapshots.
* The limit of all bytes together stays with the daemon; the store counts rows only.

This also opens the way to handing content to a caller as a path or an open file instead
of one long line of JSON; see `api/clip`, "Large messages".

What clip has on disk already, beside the database:

| Files | Where | Cleaned up |
|---|---|---|
| Thumbnails | `$XDG_CACHE_HOME/clip-daemon/thumbnails` | with their entry; 256 at most |
| Images made from an entry | `~/Pictures/Screenshots/clipboard-history` | with a wipe, and when no entry names them, after 60 s; device, inode and owner must be the recorded ones |
| Screenshots, images being edited | the runtime directory | after use, with a wipe, and at the start |
| Content being received | private temporary files | when read |

The careful part, never deleting a file that is not ours, is written and tested in
`src/history/artifacts.rs`. **`artifacts` must not be lost lightly:** without its rows
nobody cleans up the images in the user's picture folder.

## Deleted has to mean deleted

A clipboard history holds passwords and private messages. The store copies the file of a
namespace every six hours and keeps five copies, unless the namespace asks for none. **Decided:
the clipboard asks for none.** The setting is `Copies::Never` or `Copies::OnlyDamaged`, which
keeps a damaged file under another name. **Which of the two is still open and with the
owner.**

Turso does not overwrite what it deletes. The text of a deleted row stays in the unused parts
of the file until something else is written there; `tests/turso_facts.rs` fails once that
changes. So today:

* **A wipe** makes a new file, renames it into the place of the old one and removes that, its
  log and all content files. It takes 0.1 to 0.3 s for 100,000 entries.
* **Deleting some** is answered when the rows are gone, and a second later `erase.rs`
  overwrites the free bytes of the database file with zeros. For that it checkpoints, closes the
  database, takes the engine's lock on the file itself, looks whether anyone was at it in
  between, and opens it again. That takes 0.18 s for the
  full history in memory and 0.3 to 0.5 s on a busy disk, and every other question waits
  for it. It can be turned off, and whether it stays is with the owner.

**What the store has to offer for the first:** a way to start a namespace empty on purpose,
with a new file, also when nothing is wrong with it. Its `StartEmpty` does that only for a
broken database. Deleting all rows instead would leave their bytes in the file.

**What the store has to offer for the second:** the database of a namespace, closed and
exclusively held for a moment. In detail:

* no connection of the namespace is open, for reading or writing, in any process, and new
  ones wait;
* the log has been written into the file completely and is empty, and nobody was between that
  and the lock;
* a function of the daemon, or better the store itself, gets the open file and the root
  pages of all tables and indexes, `rootpage` in `sqlite_schema`;
* then the database is opened again, and not through anything the engine kept in memory,
  because old pages in there would be written again.

It is the same moment in which the store swaps a file for a snapshot, so the closing and
waiting are there already. With one file for each namespace nobody else waits. `erase.rs`
itself needs nothing of the clipboard and could move into the store as it is, for every
namespace without snapshots. If the store writes its files with other settings, such as
another size of a page, `erase.rs` refuses them until its `FORM` says the same.

## What has to change

* **Names:** `clip__entries` and so on; the index names too.
* **Limits:** every table needs one. `KeepNewest` cannot be used for `entries`: it knows
  one order for all rows, and favorites have a number of their own. The daemon goes on
  deleting by itself, and `RefuseBeyond` is only the last barrier. The same for the
  tables that hang on it, or the store would delete a content and leave its entry.
* **Deleting much:** in steps of a few hundred rows, except for a wipe, see above.
* **Reads before a write:** insert, favorite, replace and delete compare revisions first.
  Each is a `transaction()`, or, since this process is the only writer, the revisions are
  kept in memory. Digest, kind and preview are worked out before it begins, as today.
* **Reads that belong together:** the page, its total and the revision with `query_all`.
  The numbers of entries and bytes are kept in memory (`Held`) and counted again at the
  start; count them again at every `ready` as well.
* **An uncertain write:** today storage closes, `run` ends with an error and systemd
  starts the daemon again. In the new one, `reopen()` and read again. An insert can be
  repeated, because the same content is found by its digest.
* **Migrations:** the namespace begins with version 1; `upgrade.rs` goes away.
* **Allocator:** the store turns on the feature `mimalloc` of `turso`, which changes the
  memory allocator of the whole process. Measure the daemon before and after; it holds
  contents of up to 64 MiB.
* **Goes away:** ownership lock, identity and schema checks, checkpoints, the
  private-file checks, `reset-store`, `replacement.rs`, `tools/turso-contract`.

## What is lost with the old history

The store never reads the files of the earlier daemons. **Decided: nothing is carried over**
from the old shell, also not the pinned entries, and there is no importer.

Until the move the daemon keeps its own history: a file of layout 1 or 2 is taken over whole at
the first start. With the move the new namespace starts empty. Then

* **favorites** are gone, unless their owner uses `clip-daemon export-history` with the old
  version and `import-history` with the new one. The archive has everything in plain text and
  must be deleted afterwards;
* the rows of `artifacts` are gone: images already in the picture folder are not cleaned up
  any more;
* **the old file must not stay behind.** It has the whole history in plain text. The new daemon
  has to remove `clip-daemon/history` or tell the person about it. That is a question for the
  owner when the move is made.

Settings are in `settings.json`, not in the database, and stay.

## What must work without the store

**Today nothing does:** if the history cannot be opened, `run` ends and there is no socket.
That is the largest change in behaviour. It should be:

* **Works:** putting text, images and files on the clipboard (`publishText`,
  `publishFiles`, D-Bus `Publish`), also as sensitive content, which never touches the
  history; screenshots; sessions; settings; status and events. A publication that could
  not be recorded says so; it is not an error of the publication.
* **Refused with a reason**, never answered as if the history were empty: `history.query`,
  `history.search`, everything with an entry id, wipe and delete. A wipe that did not happen must not look
  like one.
* **Recording:** copies made meanwhile are dropped and counted, not queued: contents are
  large and may be private. If the store does not know the policy yet, nothing is recorded.
  Recording paused by the user must stay paused when the store comes back.

## Tests that hold this

In `tests/turso_storage.rs` unless another place is named.

| What | Test |
|---|---|
| Search is literal, in either case, for every letter | `any_part_of_any_text_is_found_as_it_stands`, and in `history_store::search::tests`: `a_search_agrees_with_looking_at_everything`, `the_case_of_letters_does_not_matter_and_everything_else_does`, `every_letter_is_found_by_its_lower_case` |
| Search finds text far inside a large entry | `multi_megabyte_payload_is_exact_and_searchable_beyond_preview`, `history_store::search::tests::a_text_across_the_parts_of_a_file_is_found` |
| The first page comes at once; a search ends when nobody wants it; a change starts it again | `history_store::search::tests`: `the_first_page_is_there_before_the_search_is_over`, `a_dropped_search_stops_and_what_it_knows_is_kept`, `a_change_begins_a_running_search_again` |
| The same on the socket, and to whom a search belongs | `api::search_tests` |
| The largest content comes back exactly, one byte more is refused | `maximum_supported_payload_round_trips_and_one_byte_over_is_rejected` |
| Favorites first, over pages, search and a restart | `pins_precede_recent_history_across_pages_search_and_restart` |
| Revisions and limits | `favorites_revisions_and_retention_limits_are_transactional` |
| Only our own images are deleted, also after a restart | `artifact_ownership_references_and_cleanup_survive_restart_and_wipe` |
| A write that failed leaves nothing | `history_store::database::tests::a_failed_change_keeps_entries_files_counters_and_revision` |
| Rows and content files agree after a start | `history_store::database::tests::rows_and_files_are_matched_at_the_next_start` |
| A wipe leaves no byte, a deletion none after a moment, also after a kill in the middle | all of `tests/turso_erasure.rs` |
| Erasing never changes a row, and touches nothing it does not know | `history_store::erase::tests` |
| Pictures made from an entry go with it | `history::mutation::tests::deleting_and_wiping_take_the_pictures_along` |
| An uncertain write closes the store | `history_store::database::tests::uncertain_transaction_outcomes_fence_until_restart_recovery` |
| A failed write loses one copy, not the recording | `capture::worker::tests::definite_storage_failure_drops_one_capture_and_keeps_capturing`, `history::capture::tests::rolled_back_insert_is_a_definite_drop_and_the_next_capture_is_stored` |
| An uncertain one stops the recording | `capture::worker::tests::uncertain_storage_failure_latches_and_requires_restart` |
| Broken settings: recording stays paused | `settings::tests::corrupt_settings_degrade_to_paused_store_limits_and_save_repairs_them` |
| Limits cannot be applied: recording stays paused | `settings::tests::retention_is_applied_directly_and_failure_stays_paused` |
| Callers hear of an outage and of its end once | `daemon::subscription::tests::history_state_emits_initial_changes_outages_and_recovery_once` |
| Killed during a large write, file system full, damaged file | all of `tests/turso_faults.rs` |
| Export and import | `history_store::archive::tests` |

These go with the file: `corrupt_and_wrong_identity_files_are_never_reinitialized`,
`reset_moves_an_unowned_store_aside_and_refuses_an_owned_one`, `history_store::upgrade::tests`,
and the test of index plans in `history_store::database::tests`.

Not covered yet, to be written before the move: every point of "Works" above with a store
that never opens; a store that comes back while the daemon runs, also with recording
paused; and favorites through export and import into the new store.

## Decided by the owner (31 December 2026)

- **The full-text index goes.** Search stays a search for a piece of text, with the same
  results. Built.
- **Search runs in the background.** It shows the first page at once and goes on behind
  it. The limit of 100,000 entries stays. Built.
- **Contents above 64 KiB are kept as files** beside the database, with their digest in
  it. Built.
- **No snapshots for the history**, so a wipe leaves nothing behind. If the file is
  damaged, the history starts empty. There are none today, and a wipe leaves nothing
  behind today. The setting comes with the move, and until then a damaged file is refused
  and `reset-store` starts a new one. A store directory of its own, as this said before, is
  not needed: every namespace has a file of its own now.
- **Nothing is carried over** from the old history, also not the pinned entries. No importer was
  built. What this daemon itself recorded is kept until the move.

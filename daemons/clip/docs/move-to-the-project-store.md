# Moving to the project store

What it takes to replace `src/history_store` with a namespace of the
[`store`](../../../store/README.md) crate. Nothing here is done yet.

In short:

1. **Search does not need the full-text index.** It only makes a plain substring search
   faster, by 30 ms at a thousand entries, and makes every copy slower to store. Drop it.
2. **Contents above 64 KiB should become files**, with their digest in the database. As
   rows, the largest do not fit into a transaction of the store.
3. **The history needs a store directory of its own.** In the shared file, deleted
   clipboard content would live on in the snapshots, up to a day and more.
4. **The daemon has to learn to run without its history.** Today it does not start.

## Today

One file, `$XDG_DATA_HOME/clip-daemon/history/history.db`, owned by this process alone
through a lock file, `synchronous=FULL`, schema version 2. One thread does all the work;
32 jobs and 128 MiB of input may wait for it.

| Table | Key | Rows | Kept |
|---|---|---|---|
| `store_meta` | `1` | one: identity, revision, sequence | overwritten |
| `effective_policy` | `1` | one: is recording on, and the limits | overwritten |
| `entries` | `id` | one per entry: MIME type, kind, size, digest, preview, favorite, `recency` | 1000 and 100 favorites by default; 100,000 and 10,000 at most |
| `payloads` | `entry_id` | the content, 16 MiB by default, 64 MiB at most | with its entry |
| `search_content` | `entry_id` | the text in lower case, and again if it is indexed | with its entry |
| `artifacts` | `path` | images the daemon wrote for an entry, 4096 at most | until the file is cleaned up |
| `entry_artifacts` | `entry_id, path` | which entries name such a file | with its entry |
| `inline_echoes` | `image_identity` | images it put on the clipboard itself, 4096 at most | until a wipe |

All contents together are limited to 256 MiB, a fixed number. `recency` is a counter; **no
entry has a time**.

### Queries

* **A page** (`query`): favorites first, then the newest, with `LIMIT` and `OFFSET`; the
  exact number of all matches; the current entry; the revision. Four reads that belong
  together, which one thread guarantees today.
* **One entry** (`get`, `get_prefix`, `summary`): by `id`, and refused if the revision is
  not the one the caller saw.
* **Insert**: read the policy; look for the same content by digest, then compare the
  bytes; either move the old entry to the front or write a new one; then apply the limits.
* **Limits** (`retain`): too large, too many, too many favorites, too many bytes together.
  After every insert and every change of the limits.
* **Artifacts**: which files nobody names any more, by `source_entry_id` and `path`.

## Search

`history.query` finds the entries that contain the text of the user **literally**, without
regard to case. No words, no ranking, no word forms. `instr(content, needle)` decides.

The full-text index (`search_grams`, the `fts` index of the engine, all sequences of three
characters) only picks candidates before `instr` looks. It is not asked at all when

* the text of the user has no three letters or digits in a row (the first two
  keystrokes of every search), or
* the entry is above 64 KiB: such entries are always read in full.

So without the index the answers are the same, only the time differs. Measured with a
release build, on a machine that was busy with other work (medians; made-up text):

| | 1000 entries of 16 KiB | 240 entries of 1 MiB |
|---|---|---|
| rare word, with index | 0.8 ms | 460 ms (not indexed) |
| rare pair, every text read | **34 ms** | 400 ms |
| common three letters, with index | 29 ms | 300 ms |
| the same scan over texts in memory | **0.6 ms** | 10 ms |
| size of the file | 71 MB | 480 MB |

What the index costs a copy, 330 entries of each kind stored in turns:

| | median | slowest |
|---|---|---|
| 65,000 bytes, indexed | **51 ms** | 560 ms |
| 66,000 bytes, above the limit, not indexed | **10 ms** | 130 ms |
| 16 KiB, indexed | 29 ms | 680 ms |
| 1 KiB, indexed | 9 ms | 110 ms |

The slowest single copy seen was 2.7 s, of 16 KiB, indexed; the store allows 1 s. The index
needs `experimental_index_method`, and is the only reason for `vendor/turso_core` and
`vendor/tantivy-sstable`.

| Way | For | Against |
|---|---|---|
| **A. No index: scan** | Same answers. No experimental feature, no vendored engine, smaller file, faster inserts. | 34 ms instead of 0.8 ms for a rare word at 1000 entries of 16 KiB; grows with the total. |
| **B. Texts in memory**, scanned there | Fastest for every search. Nothing extra on disk, nothing to keep in step but one map. | Memory: as much as the texts. So only for texts up to 64 KiB, and up to a limit. |
| **C. An index in a file of its own**, made again from the store | Fast for very long histories. | Two files that can disagree, the experimental feature stays, a rebuild at the start. |
| **D. Teach the store full-text search** | One place. | Every process that opens the file needs the feature. A fault in an experimental index hits all services. `store/DECISIONS.md` decided against it. |

**Advice: A, and B if it feels slow.** C is worth it only for a history far beyond the
default. The limit of 100,000 entries can be set today, and there a scan would take
seconds; either lower the limit or search in steps, newest first.

Entries above 64 KiB are slow today already. With contents as files (below) they are read
from there, one after another, and never held together.

## Large writes

| Write | When | Size of the transaction |
|---|---|---|
| **A new entry** | at every copy | the content, **its text in lower case**, and up to 64 KiB once more for the index. 16 MiB of text are 32 MiB of values; 64 MiB are 128 MiB |
| **The first pass after the limits were lowered** | settings | deletes up to all entries at once |
| **Wipe** | user | deletes everything, up to 256 MiB of rows |
| **Delete many** | user, up to 5000 | short statements, but up to 256 MiB of rows |
| Favorite, move to the front | user, copy again | a few hundred bytes |

The store allows 32 MiB and 1 s for one transaction, and **every service waits** while it
runs. Measured as above:

| Content | clip today | one row, nothing else | a file with `fsync` |
|---|---|---|---|
| 1 MiB text | 11 ms | 4 ms | 2 ms |
| 16 MiB text | 240 ms | 100 ms | 9 ms |
| 64 MiB text | 1.2 s | 1.3 s | 70 ms |
| 64 MiB binary | 2.1 s | 1.5 s | 370 ms |

So 64 MiB are over both limits even as a single row. 16 MiB, the default, are over the
first one if they are text, because of the copy in lower case.

### Contents as files

**Advice: yes, above 64 KiB.** Smaller ones, which is nearly every copy, stay in the row:
one write, nothing to clean up. For the others:

* `payloads/<sha-256>` in the private directory of the daemon, mode 0600, in a folder of
  mode 0700. The row has the digest and the size, as `entries` has today.
* **Write:** a temporary file, `fsync`, rename, `fsync` of the folder, then the row. A
  crash in between leaves a file without a row, never a row without its content.
* **Delete:** the row, then the file. At the start and now and then, remove files that no
  row names, except those just being written.
* **The same content twice** is one file. Compare the bytes as today, not only the digest.
* **Read:** a missing file, or one of the wrong size, is an entry that cannot be used any
  more, with a reason. That can happen after the store went back to a snapshot.
* The limit of all bytes together stays with the daemon; the store counts rows only.

This also opens the way to handing content to a caller as a path or an open file instead
of one long line of JSON; see `api/clip`, "Large messages".

What clip has on disk already, beside the database:

| Files | Where | Cleaned up |
|---|---|---|
| Thumbnails | `$XDG_CACHE_HOME/clip-daemon/thumbnails` | 256 at most |
| Images made from an entry | `~/Pictures/Screenshots/clipboard-history` | when no entry names them, after 60 s; device, inode and owner must be the recorded ones |
| Screenshots, images being edited | the runtime directory | with the session |
| Content being received | private temporary files | when read |

The careful part, never deleting a file that is not ours, is written and tested in
`src/history/artifacts.rs`. Contents are easier: they lie in a folder of our own under a
name that says what is in it. **`artifacts` must not be lost lightly:** without its rows
nobody cleans up the images in the user's picture folder.

## Deleted has to mean deleted

A clipboard history holds passwords and private messages. The store copies its file every
six hours and keeps five copies. An entry the user deletes, and a whole wiped history,
would stay in those copies for more than a day, readable for every service of the user.
Today there are no copies. (Today, too, the freed pages of the database are not
overwritten; a wipe does not erase the disk.)

So the history gets a `StoreConfig` with a directory of its own and
`snapshot_interval: None`. (The copy the store makes before a new version of the engine
still has to be dealt with: a wipe must remove it.) That also keeps up to 256 MiB of contents, and their
transactions, out of the file all others share. What is lost is the way back after damage.
If favorites should have one, they need a copy that a wipe removes as well.

## What has to change

* **Names:** `clip__entries` and so on; the index names too.
* **Limits:** every table needs one. `KeepNewest` cannot be used for `entries`: it knows
  one order for all rows, and favorites have a number of their own. The daemon goes on
  deleting by itself, and `RefuseBeyond` is only the last barrier. The same for the
  tables that hang on it, or the store would delete a content and leave its entry.
* **Deleting much:** in steps of a few hundred rows. A wipe must hide everything at once
  and be finished after a crash: first a mark in the database, then the steps.
* **Reads before a write:** insert, favorite, replace and delete compare revisions first.
  Each is a `transaction()`, or, since this process is the only writer, the revisions are
  kept in memory. Work out digest, kind, preview and lower case **before** it begins;
  today that happens inside.
* **Reads that belong together:** the page, its total and the revision with `query_all`.
* **An uncertain write:** today storage closes, `run` ends with an error and systemd
  starts the daemon again. In the new one, `reopen()` and read again. An insert can be
  repeated, because the same content is found by its digest.
* **Migrations:** the namespace begins with version 1; the migration from 1 to 2 goes away.
* **Allocator:** the store turns on the feature `mimalloc` of `turso`, which changes the
  memory allocator of the whole process. Measure the daemon before and after; it holds
  contents of up to 64 MiB.
* **Goes away:** ownership lock, identity and schema checks, checkpoints, the
  private-file checks, `reset-store`, both vendored crates, `tools/turso-contract`.

## What is lost with the old history

The store never reads the files of the earlier daemons. Starting empty is accepted for
ordinary entries, which are pushed out sooner or later anyway. Not replaceable are

* **favorites** (pinned entries, up to 100 by default): chosen by the user, kept for ever,
  and evicted last. Nothing else has them;
* the rows of `artifacts`: images already in the picture folder are not cleaned up any more.

There is a way over already: `clip-daemon export-history` writes JSON lines, and
`import-history` reads them. They keep content, MIME type and favorites, but not ids. So
the new daemon does not have to know the old file: export with the old version, import
with the new one. It needs either a step in the update notes or an option that exports
favorites only; there is none today. The file has everything in plain text and must be
deleted afterwards.

Settings are in `settings.json`, not in the database, and stay.

## What must work without the store

**Today nothing does:** if the history cannot be opened, `run` ends and there is no socket.
That is the largest change in behaviour. It should be:

* **Works:** putting text, images and files on the clipboard (`publishText`,
  `publishFiles`, D-Bus `Publish`), also as sensitive content, which never touches the
  history; screenshots; sessions; settings; status and events. A publication that could
  not be recorded says so; it is not an error of the publication.
* **Refused with a reason**, never answered as if the history were empty: `history.query`,
  everything with an entry id, wipe and delete. A wipe that did not happen must not look
  like one.
* **Recording:** copies made meanwhile are dropped and counted, not queued: contents are
  large and may be private. If the store does not know the policy yet, nothing is recorded.
  Recording paused by the user must stay paused when the store comes back.

## Tests that hold this

In `tests/turso_storage.rs` unless another place is named.

| What | Test |
|---|---|
| Search is literal, with and without index | `literal_search_uses_native_trigram_candidates_without_token_semantic_changes`, `unicode_literal_search_pagination_and_search_replacement_are_sql_consistent` |
| Search finds text far inside a large entry | `multi_megabyte_payload_is_exact_and_searchable_beyond_preview` |
| Search does not match the MIME type | `history_store::database::failure_tests::search_matches_payload_text_not_mime` |
| The largest content comes back exactly, one byte more is refused | `maximum_supported_payload_round_trips_and_one_byte_over_is_rejected` |
| Favorites first, over pages, search and a restart | `pins_precede_recent_history_across_pages_search_and_restart` |
| Revisions and limits | `favorites_revisions_and_retention_limits_are_transactional` |
| Only our own images are deleted, also after a restart | `artifact_ownership_references_and_cleanup_survive_restart_and_wipe` |
| A write that failed leaves nothing | `history_store::database::failure_tests::rollback_restores_payload_search_index_and_catalog_revision` |
| An uncertain write closes the store | `history_store::database::failure_tests::uncertain_transaction_outcomes_fence_until_restart_recovery` |
| A failed write loses one copy, not the recording | `capture::worker::tests::definite_storage_failure_drops_one_capture_and_keeps_capturing`, `history::capture::tests::rolled_back_insert_is_a_definite_drop_and_the_next_capture_is_stored` |
| An uncertain one stops the recording | `capture::worker::tests::uncertain_storage_failure_latches_and_requires_restart` |
| Broken settings: recording stays paused | `settings::tests::corrupt_settings_degrade_to_paused_store_limits_and_save_repairs_them` |
| Limits cannot be applied: recording stays paused | `settings::tests::retention_is_applied_directly_and_failure_stays_paused` |
| Callers hear of an outage and of its end once | `daemon::subscription::tests::history_state_emits_initial_changes_outages_and_recovery_once` |
| Killed during a large write, file system full, damaged file | all of `tests/turso_faults.rs` |
| Export and import | `history_store::archive::tests` |

These go with the file: `corrupt_and_wrong_identity_files_are_never_reinitialized`,
`reset_moves_an_unowned_store_aside_and_refuses_an_owned_one`, and the tests of the
migration and of index plans in `history_store::database::failure_tests`.

Not covered yet, to be written before the move: every point of "Works" above with a store
that never opens; a store that comes back while the daemon runs, also with recording
paused; a content file that is missing, cut short or without a row; a wipe interrupted
half way; favorites through export and import into the new store; and the time of a search
over the largest history that is allowed.

## Decided by the owner (31 December 2026)

- **The full-text index goes.** Search stays a search for a piece of text, with the same
  results.
- **Search runs in the background.** It shows the first page at once and goes on behind
  it. The limit of 100,000 entries stays.
- **Contents above 64 KiB are kept as files** beside the database, with their digest in
  it.
- **No snapshots for the history.** It has a store directory of its own with snapshots
  off, so a wipe leaves nothing behind. If the file is damaged, the history starts
  empty.
- **Nothing is carried over** from the old history, also not the pinned entries.

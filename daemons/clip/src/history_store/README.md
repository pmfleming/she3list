# Relational history store

`HistoryStore` synchronously submits owned requests to one storage-owner thread. The
queue holds at most 32 requests; reservations bound queued and executing input to
128 MiB, acquired before payload copies. Excess admission fails instead of waiting
with another unaccounted copy. Shutdown closes admission to the queue, drains
accepted requests, closes persisted capture admission, verifies a TRUNCATE
checkpoint, and releases ownership. Terminal shutdown failures remain latched.

The worker uses Turso 0.8.4, syscall I/O, FULL synchronous durability and foreign keys. The
database and sidecars live inside a private owned directory. The nofollow, single-link owner
lock remains held until the connection closes. An empty main file with no schema objects (a
crashed first start) is initialized; unknown identities, modified schemas, and corrupt
databases fail closed.
For anything else, `export-history` writes an engine-independent JSON Lines
archive (0600, never overwriting), `reset-store` moves the store aside without
deleting it, and `import-history` re-adds an archive under the current retention
policy. All three take the owner lock, so they refuse while the daemon runs.
Valid newly committed WAL is recovered on restart; capture
admission always starts closed.

## Contents

A content of up to 64 KiB is in `payloads`. A larger one is a file in
`history.db-contents`, and its row has the name of the file: 32 random hexadecimal digits. The
folder is of mode 0700 and the files of mode 0600. Nothing else is in the folder, and nothing
depends on where it is.

* **Writing:** the file is written and synced, then its folder, both by the thread of the
  caller; then the row is committed. A crash before the commit leaves a file without a
  row.
* **Deleting:** the row is committed as deleted, then the file is removed. A crash between
  the two leaves a file without a row as well.
* **At every start** files that no row names are removed, and so are rows whose file is
  missing or has another length.
* **Reading:** the storage thread only opens the file. The caller reads it once, and a
  deletion meanwhile takes nothing away from that.

The same content copied again is found by its digest and then compared byte by byte, before
anything is written.

## Wiping

The history is not emptied but replaced. A new file is made beside the old one as
`history.db-new`, with the policy, the revision and the records of generated files. Renaming it
to `history.db-ready` is the decision. Then the old file, its log and the contents are
removed, and the new file gets the name. A start finishes what was decided and removes what
was not.

## Erasing deleted rows

The engine leaves the bytes of a deleted row in the file. `erase.rs` overwrites them, on the
closed file, a moment after the deletion was answered. Its head says why that cannot hurt a
row and why it may be killed at any byte. It refuses to touch a file with anything it does not
know, which is logged and counted in `HistoryStore::erasures`, and the person who deleted
never sees an error from it. It also refuses when the file, its log or the lock show that
anyone else was at it since the engine was closed. A program that only reads the file and
takes no lock, such as `cp`, cannot be noticed; it finds all rows as they are, and zeros where
nothing is. While it runs, the storage thread does nothing else: a paste or a
page that comes in the middle waits for the end, up to about half a second with 100,000
entries.

It is behind the setting `leave_deleted_bytes` of `Config` and can be taken out without
touching anything else: `erase.rs`, what `database.rs` and `mod.rs` call of it, the column
`residue`, and its tests. If a released version has written the column, leave it.

## An older history

A file of layout 1 or 2 names an index that this engine is not built with, so the engine
refuses to open it. `upgrade.rs` reads it through a filter that hides the index, copies all
entries with their ids, revisions, favorites and order into a new file, and writes contents
above 64 KiB as files. Then the new file takes the place of the old, as after a wipe. A
crash before that changes nothing, and the old file is only read.

## Transactions and retention

Entries have immutable UUID identities and catalog-derived monotonically increasing
revisions. Exact raw MIME and bytes are durable; summaries independently retain
resolved MIME and content classification. An indexed digest/MIME/size candidate
lookup additionally compares BLOB bytes before promoting a duplicate. Promotion
changes revision and recency; replacement preserves ID and position. Observing
already-current exact content is a no-op, including our own publication echo.
The current entry is what was last captured or restored, tracked by the owner rather
than inferred from recency: deleting it leaves nothing current, restoring an older
entry makes it current and newest without changing its revision, and a sensitive
copy clears it. It is seeded from the newest entry at startup.
Favorite changes invalidate the previous revision. No-op favorite writes do not.

Mutations and policy changes commit retention and the catalog revision together.
Bulk deletion validates all targets before it deletes the first, in one transaction.
Category retention keeps the newest main/favorite entries independently. Global
byte retention prefers favorites, then recent main entries. A mutation's target is
protected from eviction; a result that cannot be retained causes rollback. Policy
reductions may evict favorites. Empty-category limits are supported. Defaults are
1,000 main entries, 100 favorites, 16 MiB per entry, and 256 MiB payload total; the
supported entry ceiling is 64 MiB. Total limits count raw payload bytes, not physical
index/WAL overhead. A failed COMMIT or ROLLBACK fences subsequent work until restart.

## Search

Search is a literal piece of text without regard to case, letter by letter: `Straße` finds
`STRAßE` but not `STRASSE`, and `É` is found by `é` but not by `e`. White space around the
wanted text is ignored. It is no stemming, no pattern and no query syntax. What is searched
is the whole content if it is valid UTF-8; the MIME type is not. Favorites come first, then
the ordinary history, each with the newest first.

There is no index. `search.rs` reads the entries in the order of a page and keeps, for each,
only whether it has the text. That is done on a thread of its own, which asks the storage
thread for at most 1 MiB or 8 ms of contents at a time, so that a copy never waits long.
`HistoryStore::search` returns at once, `Search::found` waits for a page, and dropping the last
handle ends the search. When the history changes, only what changed is looked at again; and a
text that begins with the one before looks only at what that one found.

## Generated artifacts

SQL ownership records persist path, source entry, image identity, creation time,
device, inode, and owner. All URI lines in bounded payloads are inspected at mutation
time and references persist relationally. Cleanup candidates exclude both live
source entries and URI references. Wipe deletes references but deliberately retains
ownership records so the backend can safely reconcile files. Only the backend
performs unlink after root/device/inode/owner checks; SQL ownership is not permission
to delete an arbitrary user URI. Verified generated-image echoes may be hidden by a
query; source deletion or replacement removes their links.

## Tests

`cargo test --locked --test turso_storage` exercises real on-disk stores, including
64 MiB exact restoration, concurrency, stale revisions, atomic bulk mutation,
retention, substring search, artifacts, private paths,
schema rejection, normal restart, and abrupt subprocess-exit WAL recovery.
`cargo test --locked --lib history_store::` additionally tests deterministic queue
and byte bounds, draining, latched shutdown failures, real-engine constraints and
query plans, the search, the takeover of an older file, and ambiguous commit/failed rollback
fencing. `--test turso_erasure` reads the files of the store byte by byte after deleting and
wiping, also after a kill in the middle. `--test turso_facts` holds what is worked around in the
engine, and fails when that is no longer needed.

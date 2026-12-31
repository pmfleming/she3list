# Moving to the project store

What it takes to replace `src/owned_store.rs`, `src/store_recovery.rs` and the storage
half of `src/history` and `src/software` with a namespace of the [`store`](../../../store/README.md)
crate. Nothing here is done yet. Sizes marked *about* are worked out from the code and
from the fixtures in `api/app/test_support`, not measured on a running desktop.

## Today

Two files in `$XDG_STATE_HOME/app-daemon`, each owned by this process alone through a
lock file, both `synchronous=FULL`:

| File | Table | Key | Rows | Kept |
|---|---|---|---|---|
| `software-catalog-turso-v1.db` | `applications` | `id` | one per program, 8192 at most | replaced as a whole |
| | `preferences` | `id` | one per application the user changed | for ever |
| | `snapshot` | `1` | one: revision, time, error | overwritten |
| | `worker_observation` | `1` | one: what `update-worker` said last, 2 MiB at most | overwritten |
| `resource-history-turso-v1.db` | `resource_points` | `target_id, timestamp_ms` | one per running application and 15 s | 24 hours |
| | `energy_points` | `target_id, timestamp_ms` | one per running application and minute | 7 days |
| | `cursor_epochs` | `target_id` | one per application with points | with its points |

`preferences` is the only table with something that cannot be found out again: the
category and the workspace a user chose for an application.

The record of launches is not in a database. It is a JSON file in the runtime
directory and stays there (`src/service/workspaces.rs`): it must survive a crash of the
daemon and must not survive the session.

### Queries

* Catalog (`src/software/store.rs`): read all of `preferences`, `applications`,
  `snapshot` and `worker_observation` at the start; one write, `replace`.
* History writes (`src/history/storage.rs`, `apply`): for each finished point, read the
  newest time stamp, the point before it and the point at the same time; merge; insert
  or update; change the cursor epoch if an old point was changed. Energy is **added** to
  its row. Once a minute old rows are deleted.
* History reads: a page by time with a cursor, the first and last time in a window, one
  summary of eight metrics over the window, and energy added up by application.

## Large writes

| Write | When | Size of the transaction |
|---|---|---|
| **Catalog, `replace`** | at any change: a program appears, a version changes, a preference is set | **All rows again.** About 0.7 KB a record, so 1 MB at about 1,500 records, and up to 2 MiB of `worker_observation` on top. 8192 records are about 6 MB. An ordinary desktop is probably below 1 MB, but not by much |
| **History after a gap** | the daemon was held up for long (stopped with a signal, starved) while the machine was awake | One sample is spread over the time it covers, up to 24 hours: **5,760 points for each application, about 20 MB each** |
| **History, old rows** | first pass after a day or more off | Deletes all points at once: few bytes in the call, but up to the whole table in the log |
| History, normal | every minute, or every 15 s while somebody looks | 4 points of about 3.4 KB for each application: about 14 KB each, 1 MB at 75 applications |
| History, end | when the daemon stops | one point and one energy row for each application |

A transaction in the store holds back **every** writer of **every** service, may take
1 s and may carry 32 MiB. Inserting was measured at about 0.2 ms a row
(`history-storage.md`), so the normal pass fits and the pass after a gap does not. Before
the move:

1. **Catalog:** write only the records that changed. The last snapshot is in memory, so
   the difference is known. Write `worker_observation` only when it changed. This is
   worth doing now, without the store: today one new version rewrites everything.
2. **History after a gap:** several transactions, for example one for each application
   and 500 points. Or do not fill a long gap at all; a flat line over hours of not
   looking says little. That second way changes what the user sees.
3. **Old rows:** leave to the store (`KeepNewest`), which deletes in small steps.

**The size of the file is a question of its own.** An application that runs all day
leaves about 20 MB of points, because each point carries its field names. Ten of them
are 200 MB. The store copies the file every six hours, keeps five copies and checks all
of it at the first opening, for every service. Either the points become smaller (numbers
in columns, no JSON), or the history gets a `StoreConfig` with a directory of its own.

## What has to change

* **Names:** `app__resource_points` and so on; the index names too.
* **Schema:** a migration is a fixed text. Today the columns for the metrics are put
  together at run time (`summary::sql_columns`).
* **Limits:** every table needs one. The points have a time to go by. `cursor_epochs`
  has none; it needs a column with the time of its last use. `applications` and
  `preferences` get `RefuseBeyond`.
* **Reads before a write:** either a `transaction()`, or keep the last point of each
  application in memory and send plain batches. The second is better: nobody else waits
  while this daemon thinks, and this process is the only writer.
* **Reads that belong together:** a history page takes five reads, held together today
  by a lock around the whole store. `query_all` shows them one state, but takes them all
  at once, so the window has to be worked out in SQL. Or compare the epoch again at the
  end.
* **An uncertain write:** today the store is closed until the daemon starts again. In
  the new one, `reopen()` and read again. Since energy is added to its row, sending a
  batch again would count it twice. Store the total of the minute instead of the
  increase, or a number for each batch.
* **Waiting:** today a store is there or not for the whole run, decided at the start.
  In the new one it comes and goes. `History` and `software::Cache` have to ask each
  time, and preferences that arrive late must raise the settings revision, or the shell
  goes on showing the defaults.
* **Calling:** today `block_on` in a blocking task that holds the lock, so a caller that
  goes away cannot interrupt a commit. The store is asynchronous. The lock has to stay
  with the write, not with the caller.
* **Allocator:** the store turns on the feature `mimalloc` of `turso`, which changes the
  memory allocator of the whole process. Measure the daemon before and after.
* **Goes away:** ownership lock, moving damaged files aside, retrying, checkpoints, the
  private-file checks. The store does all of it.

The store never reads the files of the earlier daemons, and import was dropped for it.
For this daemon that means that preferences start empty, unless it copies that one
table itself, once.

## What must work without the store

The start of the daemon and everything about launching: `applications.query`,
`refresh`, `execute` in all its forms, `operation.status`, the events, and
`applications.catalog`, put together in memory with the reason in `error`.

Refused with a reason, never answered as if it were empty: `applications.settings.update`
for a category or a workspace, `applications.history` and `applications.energyOverview`
(`daemon-unavailable`). Starting an application at login is a file in the user's
configuration and does not need the store. Measuring goes on, nothing is recorded.

## Tests that hold this

| What | Test |
|---|---|
| History cannot be read: only history is off | `service::degraded_tests::unreadable_history_is_moved_aside_and_only_history_is_disabled` |
| Another process has the store | `service::degraded_tests::a_store_owned_by_another_process_is_never_moved_aside` |
| Rows cannot be read: catalog in memory, changes refused | `service::degraded_tests::unreadable_catalog_rows_degrade_to_an_in_memory_catalog` |
| History is off: the error says so | `service::degraded_tests::disabled_history_is_reported_through_the_history_error` |
| A failed write is not counted twice | `history::persistence_tests::transaction_rollback_preserves_pending_and_retry_does_not_double_count` |
| An uncertain write closes the store | `history::persistence_tests::uncertain_commit_and_failed_rollback_fence_further_reads_and_writes` |
| Age limits | `history::persistence_tests::retention_deletes_resource_and_energy_ranges_inclusively_at_boundary` |
| Summaries and windows are right | `history::persistence_tests::sql_summaries_match_reference_without_decoding_unpaged_payloads`, `history::recovery_tests::indexed_windows_match_linear_selection_including_late_overlaps` |
| Indexes are used | `history::persistence_tests::range_queries_use_indexes` |
| Cursors after a restart and after changes | `history::recovery_tests::cursor_lifecycle_survives_restart_but_rejects_expiry_rewrites_and_backfills` |
| A crash loses nothing that was confirmed | `history::persistence_tests::process_exit_recovers_committed_wal_without_final_save` |
| Stopping saves last | `service::shutdown_tests::shutdown_drains_sampling_and_serializes_final_save_after_older_writers`, `service::shutdown_tests::cancelled_history_caller_does_not_release_the_running_worker` |
| Preferences are kept | `service::software::tests::launcher_and_catalog_share_durable_category_and_version_records`, `software::tests::turso_roundtrip_retry_removals_and_pristine_identity` |

These tests about files go with the files: `owned_store::tests`, `store_recovery::tests`,
`history::persistence_tests::unsafe_incompatible_and_corrupt_stores_fail_closed_and_legacy_json_is_untouched`.
The session tests open the history file after every shutdown
(`validate_history_after_shutdown` in `tests/support/mod.rs`) and need another check then.

Not covered yet, to be written before the move: a gap of several hours, a catalog above
1 MB, a store that comes back while the daemon runs, and preferences that arrive after
the first query.

## Decided by the owner (31 December 2026)

- **Nothing is carried over** from the old files: no history, and also not the
  categories and workspaces the person chose. The new store starts empty.
- **A file of its own.** Every daemon has its own database file, so the resource
  history lives in the app daemon's file and holds up nobody else.
- **A cache of 64 MiB for the writing connection,** for the large rewrites of the
  catalogue and of the history after a stall.

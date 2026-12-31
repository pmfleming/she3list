# How the daemon was moved to the project store

`daemons/app` is the first daemon that keeps its data with the crate
[`store`](../../../store/README.md). This says what it was, what it is, and which test
holds what. The steps for the next daemon are in
[Moving a daemon onto the store](../../README.md#moving-a-daemon-onto-the-store); how
history works from day to day is in [history storage](history-storage.md).

## Before and after

| | Before | Now |
|---|---|---|
| Files | `software-catalog-turso-v1.db` and `resource-history-turso-v1.db` in `$XDG_STATE_HOME/app-daemon` | `$XDG_STATE_HOME/she3list/she3list.app.db`, the namespace `app` |
| Damaged | moved aside, and started empty without a word | nothing is replaced; the person is asked on the socket |
| Not there at the start | off until the daemon starts again | comes back by itself, and what is in memory is written then |
| Copies | none | the store's: every six hours, the last five |
| A change to the catalog | all rows written again | only the records that differ |
| A long gap in the history | one transaction | transactions of 512 rows |

Gone with their code: the ownership lock, moving files aside, the retries, checkpoints
and file checks (`src/owned_store.rs`, `src/store_recovery.rs`,
`src/history/database.rs`).

Nothing is carried over. The old files stay where they are, and the daemon never opens,
moves or deletes them. Whoever wants the space back deletes `$XDG_STATE_HOME/app-daemon`.

## Where things are

| File | What |
|---|---|
| `src/persistence.rs`, `src/persistence/1-first.sql` | the only place that names the store's types: the tables and their limits, `Storage` with reading, writing and reopening, the question and the answer |
| `src/service/persistence.rs` | the caretaker, a task that waits for changes of the database: tells the shell, reads what is stored, stores the catalog; and preferences |
| `src/software/store.rs` | the catalog and the preferences as rows |
| `src/history.rs`, `src/history/` | the history; `payload.rs` is one point as text, `cursor.rs` the cursor |

### Tables

| Table | Rows | Limit |
|---|---|---|
| `app__preferences` | one per application the person changed | 100,000, more are refused |
| `app__applications` | one per program, 8192 at most | the same |
| `app__catalog` | one: which catalog the programs belong to | `CHECK(id = 1)` |
| `app__worker_observation` | one: what `update-worker` said last, 2 MiB at most | `CHECK(id = 1)` |
| `app__resource_points` | one per running application and 15 s | 24 hours |
| `app__cursor_epochs` | one per application with points | 24 hours after its last point |
| `app__energy_points` | one per running application and minute | 7 days |

## What had to change in the daemon

* **Live state does not come from the database.** Catalog and preferences are in memory.
  A query never waits for the database. The start waits one second for one that is being
  opened; a question about the past and a change of a preference ten, and are refused then.
* **Storage comes and goes.** Everything asks `ready()` each time. `Storage::generation`
  goes up whenever the database may hold something else than was read from it: after an
  answer of the person, and after a write with an unknown outcome. Whoever keeps a copy
  in memory compares the number and reads again.
* **Rows are absolute.** Energy was *added* to its row; a write that had to be repeated
  counted it twice. Now the sum is made before the write, and the same rows can be sent
  again. That is safe because this process is the only writer and the lock on the history
  is held over reading and writing.
* **A write belongs to the daemon, not to the caller.** A batch that is on its way is kept
  until its end is known. If the caller goes away, the next call sends the same rows again.
  If the database may be another one, or the outcome is unknown, it looks first: what is
  stored is not added again, and what belongs to a database that is gone does not come back.
* **A preference is acknowledged when it is on disk** and refused when it is not. If
  nobody knows whether it is, the code is `outcome-unknown`: the daemon reads the database
  again, and what it shows then is what is stored. Nobody should repeat the change unseen.
* **A catalog in parts.** The first transaction deletes the row in `app__catalog`, the
  last one writes it. Whoever is stopped between them starts again with the difference.
* **A history page takes two reads**: first the window, then the page, and the epoch once
  more to see that nothing came between.
* **Points are shorter.** Fields with their default value are left out. The same 22,800
  points take 31 MB in the file, with columns and indexes, and took 45 MB before.

## Large writes

Measured with `cargo test --profile store -p app-daemon --lib measure_the -- --ignored
--nocapture`: the engine is optimised, the daemon is not, on an ordinary SSD. Three runs;
the first was on a computer very busy with other builds, and has the longest times.

| Write | How it is split | Transactions | Longest |
|---|---|---|---|
| Catalog, 8192 programs (6.0 MB) and an observation of 2 MiB, all new | 2 MiB | 5 | 115 to 274 ms |
| Catalog, 8192 programs, all changed | 2 MiB | 3 | 93 to 361 ms |
| History, ten applications after 24 hours held up (57,600 points, 24 MB) | 512 rows, about 0.2 MB | 114 | 196 to 333 ms |
| History, an ordinary pass of ten applications | not split | 1 | 5 to 141 ms, usually 4 ms |

**The largest transaction carries 2 MiB**, and the limit for one is 32 MiB and 4 s. A
single row is never split; the largest is the observation, and `update-worker`'s answer
is refused above 2 MiB. The day of history took 10 to 16 s in all. Questions about the
past wait during that time; the launcher does not.

Old rows are deleted by the store, in small steps of its own.

## Memory and start

Release builds, on the same made-up data: 1500 programs, 5,700 points for each of four
applications. `tests/session/measure.rs` says how to repeat it. Both builds ran side by
side, two rounds of seven starts; the table has the medians of both rounds and the
smallest and largest value of all. Memory is what the process has for itself (anonymous).

| | Before | Now |
|---|---|---|
| Memory 3 s after the start, MB | 36, 33 (25 to 48) | 34, 37 (27 to 71) |
| Memory after 8 pages of history, MB | 82, 82 (68 to 91) | 54, 69 (51 to 121) |
| Memory without work after that, MB | 68, 85 | 53, 53 |
| Processor time in 20 s without work | 20, 10 ms | 10, 0 ms |
| Start until the first answer | 0.23, 0.36 s | 0.31, 0.49 s |
| One page of 1000 points | 0.18, 0.28 s | 0.19, 0.27 s |
| Files | 45 MB | 31 MB |

The store checks the whole file before it opens it, which is probably why the start takes
0.1 s longer. Not measured: a daemon that has run for days.

**The memory allocator decides.** The store first turned on the feature `mimalloc` of
`turso`, which replaces the allocator of the whole process. With it the medians were 60 MB
after the start and 108 MB after the pages. The feature is gone. The 64 MiB cache for
writing makes no difference here.

## The question on the socket

`applications.persistence` answers with the state, `applications.persistence.changed`
brings it at the subscription and at each change, and `applications.persistence.choose`
takes the answer. The types are in `shelllist_daemon_core::persistence`, so every daemon
says it in the same words.

```json
{"state":"broken","detail":"File is not a database","retrying":false,
 "question":{"id":1767139200000,"problem":"damaged","detail":"File is not a database",
             "last_write_ms":1767139100000,"snapshot_ms":1767121200000,"bad_snapshots":0,
             "deletes":false,"choices":["restore-snapshot","start-empty","try-again"]},
 "last_recovery":null}
```

```json
{"question":1767139200000,"choice":"restore-snapshot"}
```

* `ready`, `broken` (a person has to choose) or `without` (nobody can do anything here:
  it is being opened, another process has it, there is no directory for it).
* To wait is no message. The daemon goes on without its database.
* An answer to a question that is no longer the current one changes nothing and gets
  `stale-state`; a snapshot that does not exist `validation-error`; a database that is
  still broken `operation-failed`; one that cannot be used for another reason
  `daemon-unavailable`. In every case the event carries the question as it is now.
* `last_recovery` stays after an answer: what was replaced, from when the data are, and
  where the old file is.

## Without the database

The start and everything about launching work: `applications.query`, `refresh`, `execute`
in all its forms, `operation.status`, the events, and `applications.catalog`, put together
in memory with the reason in `error`.

Refused with a reason, never answered as if it were empty: `applications.settings.update`
for a category or a workspace, `applications.history` and `applications.energyOverview`
(`daemon-unavailable`). Starting an application at login is a file in the user's
configuration and does not need the database. Measuring goes on, and nothing is recorded:
the history has a gap there.

## Tests that hold this

| What | Test |
|---|---|
| The first start is empty and asks nothing | `service::persistence_tests::the_first_start_begins_empty_without_a_question` |
| Missing, or damaged, at the start | `…::a_database_missing_at_start_is_asked_about`, `…::a_database_damaged_at_start_is_asked_about` |
| Damaged while running; the snapshot is restored | `…::a_database_damaged_while_running_is_asked_about_and_restored_from_its_snapshot` |
| Start empty; the old file is kept | `…::starting_empty_forgets_everything_and_keeps_the_old_file` |
| Try again | `…::trying_again_replaces_nothing_and_takes_a_database_that_was_put_back` |
| There is no snapshot | `…::without_a_snapshot_none_is_offered_and_asking_for_one_changes_nothing` |
| A late answer | `…::an_answer_that_comes_too_late_does_nothing` |
| Two services on one file | `…::a_second_service_is_told_who_owns_the_file_and_takes_it_over` |
| The database comes later | `…::a_store_that_comes_back_while_the_daemon_runs_gets_the_catalog`, `…::preferences_that_arrive_after_the_first_query_reach_whoever_listens` |
| It is still being opened | `…::a_change_in_the_first_moments_waits_for_the_database` |
| A save that was cut off | `…::a_catalog_that_was_cut_off_does_not_mix_with_the_next` |
| No directory | `…::without_a_state_directory_the_history_says_so` |
| A preference with an unknown outcome | `…::an_uncertain_preference_is_answered_as_such_and_read_again` |
| A gap of several hours | `history::persistence_tests::a_gap_of_hours_is_stored_in_small_transactions`, `…::a_gap_whose_middle_fails_is_completed_later` |
| Unknown outcomes and callers that go away | `…::a_write_with_an_unknown_outcome_is_neither_lost_nor_counted_twice`, `…::a_dropped_write_is_finished_by_the_next_one` |
| History without the database | `…::without_the_database_nothing_is_recorded_and_the_history_goes_on_afterwards` |
| Age limits, plans of the queries | `…::retention_deletes_resource_and_energy_rows_that_are_too_old`, `…::range_queries_use_indexes` |
| A catalog above 1 MB | `software::store::tests::a_catalog_above_one_megabyte_is_stored_in_parts_and_then_only_what_changed`, `…::a_catalog_that_was_stored_half_is_completed` |
| Stopping saves last | `service::shutdown_tests` |
| The same with the real process and the socket | `tests/session/persistence.rs`: `a_damaged_database_is_asked_about_and_answered_over_the_socket`, `a_daemon_killed_during_a_write_loses_nothing_it_confirmed`, `a_second_daemon_ends_and_the_first_one_goes_on`, `the_files_of_the_earlier_version_are_left_alone` |

## Decided by the owner (31 December 2026)

- **Nothing is carried over** from the old files: no history, and also not the
  categories and workspaces the person chose. The new store starts empty.
- **A file of its own.** Every daemon has its own database file, so the resource
  history lives in the app daemon's file and holds up nobody else.
- **A cache of 64 MiB for the writing connection,** for the large rewrites of the
  catalogue and of the history after a stall.

## Open

- `app__applications` and `app__catalog` hold the whole catalog, but the daemon only reads
  back the revision, the time, and what `update-worker` said. The programs are composed
  anew at every start. The rows could go, and the largest write with them.
- The store copies the whole file every six hours and keeps five copies. A day of history
  is about 8 MB in the file for each application that runs all day. With many applications that is much copying for data that are
  gone after a day.

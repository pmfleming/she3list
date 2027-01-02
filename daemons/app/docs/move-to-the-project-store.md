# How the daemon was moved to the project store

`daemons/app` is the first daemon that keeps its data with the crate
[`store`](../../../store/README.md). This says what it was, what it is, and which test
holds what. The steps for the next daemon are in
[Moving a daemon onto the store](../../README.md#moving-a-daemon-onto-the-store); how
history works from day to day is in [history storage](history-storage.md).

## Before and after

| | Before | Now |
|---|---|---|
| Files | `software-catalog-turso-v1.db` and `resource-history-turso-v1.db` in `$XDG_STATE_HOME/app-daemon` | in `$XDG_STATE_HOME/she3list`: `she3list.app.db` with the preferences, the namespace `app`, and `she3list.apphistory.db` with the usage history, the namespace `apphistory` |
| Damaged | moved aside, and started empty without a word | preferences: nothing is replaced, and the person is asked on the socket. History: deleted, and begins empty without a question |
| Not there at the start | off until the daemon starts again | comes back by itself, and is read then |
| Copies | none | of the preferences, the store's: every six hours, the last five. Of the history none |
| The list of installed programs, and what `update-worker` said last | stored, written at every start | not stored: a scan finds them again |
| A long gap in the history | one transaction | transactions of 512 rows |

Gone with their code: the ownership lock, moving files aside, the retries, checkpoints
and file checks (`src/owned_store.rs`, `src/store_recovery.rs`,
`src/history/database.rs`).

Nothing is carried over. The old files stay where they are, and the daemon never opens,
moves or deletes them. Whoever wants the space back deletes `$XDG_STATE_HOME/app-daemon`.

## Where things are

| File | What |
|---|---|
| `src/persistence.rs`, `src/persistence/*.sql` | the only place that names the store's types: the tables and their limits, `Databases` with both files, `Storage` for one of them with reading, writing and reopening, the question and the answer |
| `src/persistence/question.rs` | what the daemon remembers of an open question about the history |
| `src/service/persistence.rs` | the caretaker, a task that waits for changes of either database: tells the shell and reads what is stored; and changes of preferences |
| `src/settings/store.rs` | the preferences as rows |
| `src/history.rs`, `src/history/` | the history; `payload.rs` is one point as text, `cursor.rs` the cursor |

### Tables

| Table | Rows | Limit |
|---|---|---|
| `app__preferences` | one per application the person changed, with a column for the category and one for "new workspace" | 100,000, more are refused |
| `app__history_question` | the open question about the history, or none: since when it is open, when the file was last written, whether a log was deleted, and since when the person waits. It is in this file because the other one cannot be read then | one |
| `apphistory__resource_points` | one per running application and minute, or 15 s [while somebody watches](history-storage.md#how-often) | 24 hours |
| `apphistory__cursor_epochs` | one per application with points | 24 hours after its last point |
| `apphistory__energy_points` | one per running application and minute | 7 days |

### Two files

They have nothing to do with each other: each is opened, checked, closed and replaced by
itself, one that is away refuses only what needs it, and each counts its openings.

The daemon starts a [`Store` for each of the two](../../../store/README.md#two-stores-in-one-process).
To the files it makes no difference. Everything that a `Storage` asks or is told is then about
one file, its last recovery for example, and a test can break one and leave the other.

* **The preferences** have snapshots, and a damaged or missing file waits for the person.
* **The history** is registered with `Copies::Never`. It is on disk so that the graphs
  outlast a restart. The store takes no snapshot of it. If the file is damaged or gone, at
  the start or while the daemon runs, the store deletes it with its log and begins an empty
  one at once. What is measured meanwhile waits in memory for that moment, or is not
  recorded if it takes longer. `parts` on the socket says afterwards that this happened.
* **If only the log of the history is missing, the daemon goes on without it at once.** After a
  kill the last changes can be in the file `-wal` alone, and somebody may delete that before the
  next start. The store then checks the database, finds it sound and asks (`MissingLog`). The
  daemon answers `TryAgain`: the older usage is there, and only the last changes are lost. The
  journal has a warning, and `parts` says it in `detail`, with the state `Ready`, until the
  daemon ends or the history is replaced. It says so only if the store really opened the file
  without the log: if that is back in time, it is read and nothing is lost. The daemon never
  answers this problem with an empty start, also not with one that it chose for another: if the
  engine fails on the file until it is given up and only the look before the empty start finds that the
  log is missing, the store asks again. For the preferences the person is asked.
* **If the log comes back after that, nobody reads it.** It is older than the
  database by then. The store asks (`ForeignLog`), and the daemon answers at once, as for a missing
  log: the log is renamed to `she3list.apphistory.db.foreign-<time>-wal`, the history is used as it is,
  and the journal and `detail` say where the log lies and until when. The store deletes it after
  seven days, or with the history if that is deleted before. If the log is that of a history that is
  gone, because somebody has put another file there, it is deleted at once, and `detail` says so from then
  on until the daemon ends, also while that other file cannot be opened. For the preferences the person is
  asked, and hears of it as `Unclear` with the reason in words.
* **A directory in the way** of a file that the engine makes, or anything else that the file system
  refuses before the check, is no question. The history is away with the reason and comes back
  when that is over.
* **While something in the history may still be shown, the person chooses: wait, or begin empty.** In
  three other cases the store asks even about such a file, because nothing shows that it is
  damaged, or because the disk is: the engine fails on it every time, the new file is damaged at once
  as well, or another version of the engine wrote it. In the first two the daemon passes
  [the question](#the-question-about-the-history) on. The owner
  [decided it](#decided-by-the-owner-2-january-2027).
* **When nothing in it would be shown any more, the daemon answers itself.** That is seven days after
  the last write, because the energy is kept for so long. (The graphs are kept for one day. Both are
  in one file, and while that cannot be opened nobody can read whether it has any energy.) The daemon
  chooses the empty start: the old file is deleted with the files beside it, and the journal has a
  warning that says why. Until then it has the store look again every ten minutes, whether the person
  has answered or not, there are no graphs, and `parts` says that and until which day. The store looks
  once more before it deletes the file. The daemon never answers for the preferences.
* **The time of the last write is that of the file and its log,** as the file system has it: when
  either was changed last. The rows would say it better, but all of these are cases in which nobody
  can read them. Somebody who copies the file makes it look newer, and then it is kept for longer.
  A time that has not come yet counts as the time of the question, so a wrong clock keeps
  the history away for seven days at most.
* **Damage that is found after an answer.** If the log of an older file lies beside a damaged one, the
  daemon answers for the log first, and then the store asks about the damage too, because somebody has
  answered. The daemon chooses the empty start at once, and after ten minutes if it finds that question
  at a start: nothing in such a file can be shown. If the history was replaced in the last seven days
  already, it is the disk that damages it, and the person is asked as above.
* **Plain damage is not meant by this.** If a complete check finds the file damaged, twice, the store
  begins an empty one at once, as decided on 31 December 2026: nothing in such a file can be shown
  again, however long anybody waits. That is also so if the history was replaced the day before. Then
  the new one goes as well, with what was recorded since.
* **A file of another engine waits only ten minutes.** This engine will never read it, so to
  wait longer is no use. But the store says "another engine" after a single failed look, and also if the
  engine only panicked, which a sound file can cause. The daemon cannot tell these apart, but
  an error that has passed after ten minutes is not met by the second look. And whoever goes
  back to the earlier version in that time still has the history.
* **These never give the file up,** however long they last, because the store asks no question
  then: another process has the file, the disk is full or something else is in the way of the
  copy that the store makes before a new engine touches a file, or the file cannot be opened
  for another reason. A file that this engine can read is opened and kept, whichever
  version wrote it. A file of a newer version of the *store* is not given up either: it is
  away, with the reason in `parts`, until that version is back. The person is asked about none of
  these: what is in the way is not the file, so to delete the file would help nobody.
* **No transaction is about both.** If the daemon is killed between a write to one and a
  write to the other, one has it and the other has not. Nothing is wrong then: no row of
  one refers to the other, and what the history loses is what it always loses, the
  minutes that were not stored yet.

## What had to change in the daemon

* **Live state does not come from the database.** Catalog and preferences are in memory.
  A query never waits for the database. The start waits one second for one that is being
  opened; a question about the past and a change of a preference ten, and are refused then.
* **Storage comes and goes.** Everything asks `ready()` each time. The store
  counts how often it has opened the database (`Storage::opening`), also when nobody saw it
  away. Whoever keeps a copy in memory compares the number and reads again: after an answer
  of the person, after a write with an unknown outcome, and when it came back by itself. A write goes
  through the handle from the time of that reading, which the store refuses once the
  database was gone, also when it is back.
* **Rows are absolute.** Energy was *added* to its row; a write that had to be repeated
  counted it twice. Now the sum is made before the write, and the same rows can be sent
  again. That is safe because this process is the only writer and the lock on the history
  is held over reading and writing.
* **A write belongs to the daemon, not to the caller.** A batch that is on its way is kept
  until its end is known. If the caller goes away, the next call sends the same rows again.
  If the database may be another one, or the outcome is unknown, it looks first: what is
  stored is not added again, and what belongs to a database that is gone does not come back.
* **A preference has columns and no JSON.** No category is `NULL` if the person never chose
  one, and `''` if the person wants none. The workspace is not stored, it follows from the
  category. A change writes its own field only, and the database refuses a category that it
  does not know.
* **A preference is acknowledged when it is on disk** and refused when it is not. If
  nobody knows whether it is, the answer is `Unknown(Unconfirmed)`: the daemon reads the database
  again, and what it shows then is what is stored. Nobody should repeat the change unseen.
  If somebody puts another file in the place of the database while it is in use, or deletes its
  log, the store notices that at the next change: the change is refused, or has that answer if it
  happened during the commit. About another file the person is asked; what was in the log is
  saved. Without a change it takes up to five seconds until the store notices.
* **A history page takes two reads**: first the window, then the page, and the epoch once
  more to see that nothing came between.
* **Points are shorter.** Fields with their default value are left out. The same 22,800
  points take 30 MB in the file, with columns and indexes, and took 45 MB before.

## Large writes

Measured with `cargo test --profile store -p app-daemon --lib measure_the -- --ignored
--nocapture`: the engine is optimised, the daemon is not, on an ordinary SSD. Three runs;
the first was on a computer very busy with other builds, and has the longest times.

| Write | How it is split | Transactions | Longest |
|---|---|---|---|
| History, ten applications after 24 hours held up (57,600 points, 24 MB) | 512 rows, about 0.2 MB | 114 | 196 to 333 ms |
| History, an ordinary pass of ten applications | not split | 1 | 5 to 141 ms, usually 4 ms |

**The largest transaction carries 0.2 MB**, and the limit for one is 32 MiB and 4 s. The day of history took 10 to 16 s in all. Questions about the
past wait during that time; the launcher does not.

Old rows are deleted by the store, in small steps of its own.

## Memory and start

Release builds, on the same made-up data: 1500 programs, 5,700 points for each of four
applications. `tests/session/measure.rs` says how to repeat it. Both builds ran side by
side on a busy computer, two rounds of seven starts; the table has the medians of both
rounds and the smallest and largest value of all. "Now" is with two files, without the
stored list of programs, and with the third round of the store. Memory is what the process has for itself (anonymous).

| | Before | Now |
|---|---|---|
| Memory 3 s after the start, MB | 36, 34 (23 to 56) | 31, 39 (30 to 76) |
| Memory after 8 pages of history, MB | 79, 68 (57 to 100) | 74, 73 (52 to 120) |
| Memory without work after that, MB | 79, 68 | 74, 72 |
| Processor time in 20 s without work | 30, 0 ms | 30, 0 ms |
| Start until the first answer | 0.52, 0.30 s | 0.58, 0.37 s |
| One page of 1000 points | 0.35, 0.23 s | 0.35, 0.25 s |
| Files | 45 MB | 30 MB |

The store checks the whole file before it opens it, which is probably why the start takes
0.07 s longer. Memory is the same within what one build differs from itself. Not measured: a daemon that has run for days.

The daemon uses the ordinary allocator of the system. The 64 MiB cache for writing makes no
difference to these figures.

## The question about the history

Without an answer everything is as it was before there was a question. So nobody has to answer, and
the panel that shows it can come later.

| The history cannot be read because | Is the person asked? | Why |
|---|---|---|
| the engine fails on the file every time (`Unclear`) | yes, until seven days after the last write | nobody knows whether anything is wrong with it, and what is in it may still be shown |
| it is damaged, less than seven days after the one before it was replaced, and the store has found that after an answer, or in the file that has just taken the place of a damaged one (`DamagedAgain`) | yes, as long | it may be the disk, and the file may be sound |
| it is gone, and its log is still there, when the store has asked about it before (`Missing`) | yes, as long | somebody may have moved it away, and can put it back |
| one of these, and it was written last more than seven days ago | no | nothing in it would be shown. The daemon begins an empty one after ten minutes |
| it is gone with its log | no | nothing is left to wait for. The history begins empty, at once or after ten minutes |
| the store finds it damaged and has not asked about it | no | it begins empty at once. Within seven days of a replacement this is [not decided](#decided-by-the-owner-2-january-2027) |
| another version of the engine wrote it | no | the owner has decided that one: it is given up after ten minutes |
| only its log is missing, or the log beside it is not its own | no | the daemon goes on without the log at once |
| another process has it, the disk is full, something is in the way, or a newer version of the store wrote it | no | that says nothing about the file, and to delete it would not help |

* **The state has it as a type:** `Kept::history` is a `HistoryQuestion` for as long as the person can
  choose, and it comes with everything else that a watcher of `applications.persistence.changed`
  gets. It says since when the history cannot be read, why, when it was last written, until when
  the daemon waits, whether a log was deleted, and since when the person waits, if they have chosen that.
  While it is there nothing is recorded.
* **It is told as soon as the store has looked,** not after the ten minutes in which most of these
  errors pass. A panel can wait a little before it shows it: `since_ms` says how old the question is.
* **`applications.history.answer` takes the answer.** Whoever can call the other methods of this
  daemon can call this one. It carries `since_ms`, which names the question.
* **To wait is written down,** so a panel does not ask again at every opening or after a restart. The
  daemon looks at the file as before, and gives it up on the same day. It is acknowledged when it is
  on disk. If the preferences cannot be stored just then, the answer is refused with `NotStored`: the
  daemon waits all the same, but the next start would ask again.
* **To begin empty can also be chosen later,** after having chosen to wait. The daemon gives the same
  answer to the store as it does by itself after the seven days, so the store deletes the same and
  looks at the file once more before. `last_recovery` and the journal say what happened, and the
  journal says that it was the person.
* **An answer that comes too late deletes nothing** and says what is true: the history can be read
  again (`Readable`), also if only that last look has found it out; it has begun empty since
  (`BegunEmpty`); or it is another question by now (`Another`).
* **It is the same question after a restart** as long as nobody has written into the file. Another time
  of the last write is another file or another state of it, and the person is asked anew. If the
  history could be read in between, the question is over.

## The question on the socket

`applications.persistence` answers with the state, `applications.persistence.changed`
brings it at the beginning of a watch and at each change, and `applications.persistence.choose`
takes the answer about the preferences. The types are in `shelllist_daemon_core::persistence`, so
every daemon says it in the same words. What only this daemon has, the question about the history, is
beside them in `app_api::kept`.

* `Ready`, `Broken` (a person has to choose) or `Without` (nobody can do anything here:
  it is being opened, another process has it, there is no directory for it).
* To wait is no message. The daemon goes on without its database.
* An answer to a question that is no longer the current one changes nothing and is
  refused. `NotChosen` has a word for each reason: another question, a snapshot that does not
  exist, a choice that was not offered, a database that is still broken, and one that cannot
  be used for another reason. In every case the stream has the question as it is now.
* `state` and `question` are about the preferences. `parts` has an entry with the name
  `history` while the history cannot be used, and also later if it once began empty or has lost
  its last changes with its log, or a log that is not its own was set aside. It has
  a state, a detail and a last recovery of its own. It is empty when there is nothing to say.
* `last_recovery` stays after an answer: what was replaced, from when the data are, and
  where the old file is.

## Without the database

The start and everything about launching work: `applications.query`, `refresh`, `execute`
in all its forms, `operation.status`, the events, and `applications.catalog`, put together
in memory with the reason in `error`.

Refused with a reason, never answered as if it were empty:

* `applications.history` and `applications.energyOverview` with `Unavailable`;
* `applications.settings.update` for a category or a workspace with `NotChanged::NotStored`.

Starting an application at login is a file in the user's configuration and does not need the
database. Measuring goes on, and nothing is recorded: the history has a gap there.

## Tests that hold this

| What | Test |
|---|---|
| The first start is empty and asks nothing | `service::persistence_tests::the_first_start_begins_empty_without_a_question` |
| A damaged history, at the start and while running | `…::a_damaged_history_begins_empty_and_refuses_no_preference` |
| A history that cannot be opened | `…::a_history_that_cannot_be_opened_is_named_and_refuses_no_preference` |
| A question about the history is answered by the daemon, one about the preferences never | `…::the_daemon_answers_a_question_about_the_history_itself`, `…::the_daemon_never_answers_for_the_preferences` |
| An error that passes | `…::a_history_that_passing_errors_kept_away_is_not_given_up` |
| One that stays: the history is kept until everything in it is too old | `…::a_history_is_given_up_only_when_everything_in_it_is_too_old` |
| A history that another version of the engine wrote | `…::a_history_of_another_engine_begins_empty_and_the_preferences_stay` |
| The same when the file can be read at the last look, when it cannot be copied, and when another process has it | `…::a_history_of_another_engine_that_can_be_read_after_all_is_kept`, `…::a_history_of_another_engine_that_cannot_be_copied_is_not_given_up`, `…::a_history_of_another_engine_that_is_in_use_is_not_given_up` |
| Preferences that another version of the engine wrote | `…::preferences_of_another_engine_wait_for_the_person` |
| The question about the history, over the socket: each reason and all that is told | `…::question::the_question_about_the_history_is_told_with_its_reason` |
| The person waits, and a restart | `…::question::a_person_who_waits_is_not_asked_again_at_the_next_start` |
| The person begins empty, at once and after waiting; two at the same moment; the new file cannot be read either | `…::question::a_person_can_begin_an_empty_history_also_after_waiting`, `…::question::of_two_who_give_the_history_up_one_is_told_that_it_is_done`, `…::question::a_new_history_that_cannot_be_read_either_is_the_next_question` |
| A late answer: the history can be read, or it is another question | `…::question::a_history_that_can_be_read_again_is_not_given_up_by_a_late_answer`, `…::question::an_answer_for_another_question_about_the_history_does_nothing` |
| The daemon ends and starts while nobody has answered | `…::question::an_open_question_about_the_history_outlasts_a_restart` |
| The seven days are over, without an answer and with "wait" | `…::question::the_seven_days_end_the_question_about_the_history_without_an_answer` |
| What is no question to the person | `…::question::what_says_nothing_about_the_history_is_no_question` |
| The answer "wait" cannot be stored, or nobody knows whether it was | `…::question::nobody_is_told_that_the_daemon_remembers_what_it_cannot_write_down`, `…::question::an_uncertain_answer_about_the_history_is_answered_as_such` |
| The same with the real process | `tests/session/persistence.rs`: `a_person_who_waits_for_the_history_is_remembered_after_a_kill`, `a_person_begins_an_empty_history_over_the_socket` |
| A disk that damages every file | `…::a_history_that_is_damaged_every_time_is_not_replaced_all_the_time`, `…::a_history_on_a_bad_disk_is_kept_also_if_an_old_log_is_found_first` |
| A history that was replaced and is damaged again, within seven days and later | `…::a_history_that_was_replaced_and_is_damaged_again` |
| A log is deleted, and then the history cannot be opened for a reason that is no question | `…::a_deleted_log_is_told_while_the_history_cannot_be_opened` |
| The two rates: no gap, no second point, the same energy over the whole time | `history::rate_tests` |
| Watching ends with the connection | `tests/session/socket.rs`: `the_usage_is_read_often_only_while_somebody_watches_it` |
| Missing, or damaged, at the start | `…::a_database_missing_at_start_is_asked_about`, `…::a_database_damaged_at_start_is_asked_about` |
| The log deleted after a kill, with the real process | `tests/session/persistence.rs`: `a_log_that_is_missing_after_a_kill_is_asked_about` for the preferences, `a_history_without_its_log_is_kept_and_nobody_is_asked` for the history |
| The log of the history missing, also when the engine fails on the file first | `…::a_history_without_its_log_goes_on_without_the_last_changes`, `…::a_history_without_its_log_is_kept_when_the_engine_failed_on_it_first` |
| The log comes back: too late, and in time | `…::a_history_log_that_comes_back_too_late_is_kept_and_named`, `…::a_history_goes_on_at_once_without_a_log_that_is_not_its_own`, `…::nothing_is_called_lost_if_the_log_came_back_in_time` |
| Only the last look finds that the log is missing | `…::a_history_is_not_given_up_if_the_last_look_finds_only_its_log_missing` |
| A directory in the place of a file of the engine | `…::a_directory_beside_the_history_costs_nothing` |
| Damaged while running; the snapshot is restored | `…::a_database_damaged_while_running_is_asked_about_and_restored_from_its_snapshot` |
| Start empty; the old file is kept | `…::starting_empty_forgets_the_preferences_and_keeps_the_old_file` |
| Try again | `…::trying_again_replaces_nothing_and_takes_a_database_that_was_put_back` |
| There is no snapshot | `…::without_a_snapshot_none_is_offered_and_asking_for_one_changes_nothing` |
| A change made to a database that is gone | `…::a_change_made_to_a_database_that_is_gone_is_refused` |
| A late answer | `…::an_answer_that_comes_too_late_does_nothing` |
| Two services on one file | `…::a_second_service_is_told_who_owns_the_file_and_takes_it_over` |
| The database comes later | `…::preferences_that_arrive_after_the_first_query_reach_whoever_listens` |
| It is still being opened | `…::a_change_in_the_first_moments_waits_for_the_database` |
| Nothing is written about the catalog | `…::the_catalog_costs_no_write` |
| No directory | `…::without_a_state_directory_the_history_says_so` |
| A preference with an unknown outcome | `…::an_uncertain_preference_is_answered_as_such_and_read_again` |
| A gap of several hours | `history::persistence_tests::a_gap_of_hours_is_stored_in_small_transactions`, `…::a_gap_whose_middle_fails_is_completed_later` |
| A batch for a history that has begun empty since | `…::a_batch_for_a_database_that_is_gone_brings_nothing_of_it_back` |
| A batch that always fails | `…::a_batch_that_fails_three_times_over_long_is_given_up`, `…::a_batch_that_fails_often_but_not_for_long_is_kept` |
| Unknown outcomes and callers that go away | `…::a_write_with_an_unknown_outcome_is_neither_lost_nor_counted_twice`, `…::a_dropped_write_is_finished_by_the_next_one` |
| History without the database | `…::without_the_database_nothing_is_recorded_and_the_history_goes_on_afterwards` |
| Age limits, plans of the queries | `…::retention_deletes_resource_and_energy_rows_that_are_too_old`, `…::range_queries_use_indexes` |
| Preferences: a restart, a failed write, a category that is none of ours | `settings::store::tests` |
| A change of one field leaves the other as it is stored | `…::a_change_leaves_the_other_field_as_it_is_stored` |
| Stopping saves last | `service::shutdown_tests` |
| The same with the real process and the socket | `tests/session/persistence.rs`: `a_damaged_database_is_asked_about_and_answered_over_the_socket`, `a_daemon_killed_during_a_write_loses_nothing_it_confirmed`, `a_second_daemon_ends_and_the_first_one_goes_on`, `a_damaged_history_begins_empty_and_the_preferences_stay`, `the_files_of_the_earlier_version_are_left_alone` |

## Decided by the owner (2 January 2027)

- **The daemon begins an empty history by itself only when the old one is worthless anyway:** if the
  last write is older than what is kept. Until then it keeps trying and says so, and there are no
  graphs. A file that another version of the engine wrote is still given up after ten minutes.
- **A log that is not the history's own does not hold it up.** The history goes on at once, and the
  daemon says where the log lies. The store keeps it for seven days.
- **A history whose damage the store itself finds is given up** and begins empty.
- **A second damage within seven days of a replacement: wait.** The new history is kept, and comes back
  when the disk can read it.
- **While the history cannot be read, a question in the panel: the person chooses between waiting and
  beginning empty.** The question was what should happen in the seven days in which nothing is recorded and
  there are no graphs. The daemon tells the question and takes the answer; the panel that shows it is not
  built yet.

  *Read from that, and not said by the owner:* until somebody answers, the daemon waits as before, and the
  seven days still end the wait, also if the person has chosen to wait. After them nothing in the file would be
  shown, so there is nothing left to wait for.

What the daemon and the store do about a second damage, by who finds it:

| Who finds it | When | Left to show | What happens |
|---|---|---|---|
| The store itself, and no question is open | at any time | any | It begins empty in the same look. Only if the new file fails in that look as well, there is a question, and then it is as in the third row. |
| A look after an answer about a log | never replaced, or more than seven days ago | any | The daemon begins empty at once. |
| A look after an answer about a log | within seven days | the last write is less than seven days old | The history is kept, and [the person is asked](#the-question-about-the-history). Until they answer with "begin empty", the daemon has the store look again every ten minutes, until seven days after the last write. |
| A look after an answer about a log | within seven days | the last write is seven days old or more | The daemon begins empty at once. |

The first row is with the owner (2 January 2027): within seven days of a replacement the first of the
two decisions says what the row says, and the second says to wait. Until that is decided it stays as
it is.

## Decided by the owner (1 January 2027)

- **A history that another version of the engine wrote, and this one cannot read, is given
  up** and begins empty, like a damaged one. It can happen after an update. It costs the
  graphs of a day and the energy of a week. The preferences are not meant: in the same case the
  person is asked about them.

## Decided by the owner (31 December 2026)

- **Nothing is carried over** from the old files: no history, and also not the
  categories and workspaces the person chose. The new store starts empty.
- **A file of its own.** Every daemon has its own database file.
- **The history: "Stored, not in backups"** (17:25). It is on disk, so that the graphs
  outlast a restart, but in a file of its own without snapshots. If that is damaged the
  graphs begin empty, and nothing else is lost.
- **Recording less often** (17:28): "the application resource data may be being recorded too
  often - reduce it in the background & increase it when the panel is visible". How, and what
  it saves, is in [history storage](history-storage.md#how-often).
- **A cache of 64 MiB for the writing connection,** for the large writes of the history
  after a stall. When this was decided the list of programs was stored too.
- **The list of installed programs is not stored** (17:22): "Drop them." The daemon wrote it
  at every start and never read it back. It keeps what a scan cannot find again, the
  preferences and the usage history. Both name an application by its desktop id, which
  the scan finds again, and refer to no other row: a preference for a program that is
  away for a while waits for it, and its history ages like any other.
  What `update-worker` said went too. The daemon asks it at each start, so versions are
  missing from the catalog for the first seconds, and `observed_at` is the time at which
  this run first put the catalog together.

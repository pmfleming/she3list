# Index of the contracts

**The contracts themselves are the `#[contract]` attributes in `logic/src/`.** They
hold each promise, in plain words and in Lean, and `tv` reads nothing else. This
page only says where to look and what changed since the first draft. If it
disagrees with the code, the code is right. On 2 January 2027 all 44 are proved; the
proofs are in `proofs/StoreLogic`, at the root of the repository. For the state of each
proof, ask the ledger:

```text
tv status            what is proved, and what waits for approval
tv explain <id>      one contract, its evidence and its history
```

| Contract | On | Draft |
|---|---|---|
| `store.commit.committed` | `commit::settle` | STORE-COMMIT-1, changed |
| `store.commit.rolled_back` | `commit::settle` | STORE-COMMIT-2, stronger, changed |
| `store.life.usable_needs_ownership` | `lifecycle::usable` | STORE-LIFE-1 |
| `store.life.fenced_stays` | `lifecycle::apply` | STORE-LIFE-2 |
| `store.life.disabled_stays` | `lifecycle::apply` | STORE-LIFE-3 |
| `store.life.usable_only_when_prepared` | `lifecycle::apply` | STORE-LIFE-4 |
| `store.life.uncertain_is_unusable` | `lifecycle::apply` | STORE-LIFE-5 |
| `store.queue.accepted_fits` | `queue::admit` | STORE-QUEUE-1 |
| `store.queue.refuse_never_drops` | `queue::admit` | STORE-QUEUE-2 |
| `store.queue.admit_answers` | `queue::admit` | STORE-QUEUE-3 |
| `store.queue.turn_has_work` | `queue::next_turn` | STORE-QUEUE-4 |
| `store.queue.turns_go_round` | `queue::next_turn` | STORE-QUEUE-5; to be replaced by the next one |
| `store.queue.nobody_is_passed_twice` | `queue::next_turn` | new |
| `store.queue.busy_is_reported` | `queue::after_busy` | STORE-QUEUE-6 |
| `store.recovery.only_alone_replaces` | `recovery::open_action` | STORE-RECOVERY-1, changed |
| `store.recovery.only_unreadable_is_replaced` | `recovery::open_action` | STORE-RECOVERY-2, changed |
| `store.recovery.nothing_replaced_unasked` | `recovery::open_action` | new |
| `store.recovery.done_as_chosen` | `recovery::open_action` | new |
| `store.recovery.nobody_joins` | `recovery::open_action` | STORE-RECOVERY-3, changed |
| `store.recovery.first_opens_checked` | `recovery::open_action` | STORE-RECOVERY-4, changed |
| `store.recovery.asks_if_there_are_copies` | `recovery::on_damage` | new |
| `store.recovery.only_the_open_question` | `recovery::consider` | new |
| `store.recovery.trying_again_replaces_nothing` | `recovery::chosen_by`, `open_action` | new |
| `store.recovery.trying_again_leaves_the_file` | `recovery::choice_now`, `open_action` | new |
| `store.recovery.asked_is_waited_for` | `recovery::choice_now`, `open_action` | new |
| `store.recovery.each_time_means_each_time` | `recovery::choice_now`, `on_damage`, `open_action` | new |
| `store.recovery.a_choice_is_for_one_database` | `recovery::is_over` | new |
| `store.recovery.an_answer_is_for_its_problem` | `recovery::carried_out` | new |
| `store.recovery.deleted_as_laid_down` | `recovery::deletes` | new |
| `store.recovery.done_as_told` | `recovery::deletes_now` | new |
| `store.recovery.alarms_are_bounded` | `recovery::suspect` | STORE-RECOVERY-5 |
| `store.engine.same_or_out` | `recovery::engine_rule` | STORE-ENGINE-1 |
| `store.engine.copy_before_upgrade` | `recovery::engine_rule` | STORE-ENGINE-2 |
| `store.log.thresholds` | `log::emptying` | STORE-LOG-1 |
| `store.snapshot.restores_newest_good` | `snapshot::choose` | STORE-SNAPSHOT-1, stronger |
| `store.snapshot.empty_only_when_all_bad` | `snapshot::choose` | STORE-SNAPSHOT-2 |
| `store.snapshot.newest_stay` | `snapshot::expired` | STORE-SNAPSHOT-3, corrected |
| `store.retention.excess_rows` | `retention::excess_rows` | STORE-RETENTION-1 |
| `store.retention.fresh_rows_stay` | `retention::oldest_kept` | STORE-RETENTION-2 |
| `store.migration.runs_what_is_missing` | `migration::plan` | STORE-MIGRATION-1, stronger |
| `store.migration.newer_is_left_alone` | `migration::plan` | STORE-MIGRATION-2 |
| `store.due.after_clock_change` | `due` | STORE-DUE-1 |
| `store.directory.one_layout` | `directory::enter` | new |
| `store.directory.nothing_is_hidden` | `directory::enter` | new |

## Statements that differ from the draft

- **`store.snapshot.newest_stay` was wrong**: it did not say what it promised. It
  counted the entries of the answer but not that they differ, so a function that
  names one snapshot three times would have met it while deleting one instead of
  three. It now says that no place is named twice and that every place exists.
- **`store.snapshot.restores_newest_good` and `store.migration.runs_what_is_missing`**
  spoke only about answers of one kind, and so would have allowed a panic. They now
  say first that there is always an answer. With `store.queue.admit_answers` and
  `store.queue.turn_has_work`, which said so already, no loop and no sum or
  difference in this core can overflow or panic.
- **`store.commit.rolled_back`** promised that everything else is uncertain without
  stating it. It now does.

The two about `directory::enter` came later, with the second storage layout.

## Changed on 31 December 2026

The owner decided that nothing is replaced unless a person has chosen it, and that a
namespace can do without snapshots. `recovery::open_action` therefore has two more
arguments, what was `Chosen` and what the owner of the data laid down for `Damage`.

- **`store.recovery.only_unreadable_is_replaced`** allows more than before: a file that a
  check could not judge may be replaced too, if a person has chosen that. A sound or newer one
  still never is.
- **`store.recovery.only_alone_replaces`, `nobody_joins` and `first_opens_checked`** promise the
  same as before, now for every choice as well.
- **New**: `nothing_replaced_unasked` is the owner's decision itself, `done_as_chosen` that a
  choice is not mistaken for another one, `only_the_open_question` that an answer counts only
  for the question it was given to, and `asks_if_there_are_copies` who is not asked.
- **New, and later on the same day**: `trying_again_replaces_nothing`. To try again was the same
  as to choose nothing, and in a namespace without snapshots that means to start empty. It is a
  choice of its own now, `Chosen::Keep`. The statements above did not change with it. It is
  about what the request means by itself. For a while its words also promised something about a
  replacement that had begun before, which the statement does not say; they no longer do.
- **Changed for the owner's "Ask me each time"**, with a fourth kind of `Copies` and a fourth
  `Request`, `DeleteAndStartEmpty`: `asks_if_there_are_copies` names the two kinds that start
  empty, because taking no snapshots is no longer the same (its name is older than that), and
  `only_the_open_question` accepts the deletion only where it is left to the person.
- **New with it**: `each_time_means_each_time` is that decision itself, and
  `deleted_as_laid_down` says when a database is deleted and not kept under another name.
- **New, about what the next process does with a choice**: `a_choice_is_for_one_database`, that
  it is over once another database is there, and `done_as_told`, that the old database is
  deleted or kept as the person was told, whatever is laid down by then. `deleted_as_laid_down`
  has the same statement and says in its words that it is about what is laid down and told.
- **New for all kinds**: `asked_is_waited_for`, once a person was asked nothing is replaced
  before the answer, whatever was begun without him, and `trying_again_leaves_the_file`, which holds whatever was begun
  before. Both are about `choice_now`, which decides what holds when a request, an open
  question and a replacement that was begun come together. That was code outside the core.
- **Changed again on 1 January 2027**: `asked_is_waited_for` held for an empty start that had
  begun unasked only while the file was there. If somebody deleted it meanwhile, that start was
  finished without an answer. Now the statement has no such condition (`b = .No ∨ b = .Unasked`),
  and `choice_now` has the arm for it. The other two contracts on `choice_now` keep their
  statements.
- **New for the owner's "State it for many turns"**: `store.queue.nobody_is_passed_twice`. The
  statement of `turns_go_round` is about one turn. The new one takes any run of turns, in
  which everybody else's work may come and go: if somebody is served twice, whoever had work
  all the time was served in between. The bound is the one that the code keeps, for a simple
  reason: at every turn in which somebody waits and is not served, the way round from the one
  served last to him gets shorter, and it would have to be as long as before when the same one
  is served again. `turns_go_round` and its proof stay until the owner has approved the new
  wording.
- **`store.snapshot.empty_only_when_all_bad`** has the same statement and other words: the
  database no longer starts empty because of that answer.

All of this was proved or checked again on 1 January 2027, about the code as it is now:

| Changed | In | Contracts on it |
|---|---|---|
| `open_action`, `replaces_file`; the types `MainFile` (`Gone`), `Check` (`Unclear`), `Action` | `recovery.rs` | the six on `open_action` |
| `replacement`, `on_damage`, `consider`, `offers`, `chosen_by`; the types `Chosen`, `Damage`, `Copies`, `Request`, `Answer` | `recovery.rs`, new | `asks_if_there_are_copies`, `only_the_open_question`, `trying_again_replaces_nothing` |
| `choice_now`, `deletes`; the type `Begun` | `recovery.rs`, new | `trying_again_leaves_the_file`, `asked_is_waited_for`, `each_time_means_each_time`, `deleted_as_laid_down` |
| `is_over`, `deletes_now`; the type `About` | `recovery.rs`, new | `a_choice_is_for_one_database`, `done_as_told` |
| nothing in `next_turn`, only one more contract on it | `queue.rs` | `store.queue.nobody_is_passed_twice`; the proofs of the others stand |
| `engine_rule`: one more case for `MainFile` | `recovery.rs` | `store.engine.same_or_out`, `store.engine.copy_before_upgrade`, same statements |
| the type `Waiting` (`Choice`) | `lifecycle.rs` | the five `store.life` contracts, same statements and functions |

## Changed on 1 January 2027

The owner decided that the store compares its file before every commit. It does so after the commit
as well, and `commit::settle` has one more argument for that: whether the file was still in its
place.

- **`store.commit.committed`** promises more than before: "stored" is said only if the `COMMIT`
  succeeded **and** the file it was sent to was still the database afterwards.
- **`store.commit.rolled_back`** has the same words. Its statement counts a `COMMIT` that succeeded
  in a file which has lost its place among what is uncertain.

Both have to be approved in the new wording.

Later on the same day the looks began to compare the log too. Nothing in the contracts changed for
that. What a `COMMIT` writes goes into the log, and the log is a part of the database until it is emptied. So
"the file it was sent to was still the database afterwards" says both, and `in_place` in the statement
is the answer for both files.

## New on 2 January 2027

- **`store.recovery.an_answer_is_for_its_problem`**: "An answer replaces a database that is still
  there only if the last look finds the very problem that the person was asked about." The owner
  wants it as a contract in these words. The code has done so since 1 January, but outside of this
  crate, where no statement could speak of it. It is `carried_out` now, which has the last word
  before anything is replaced, and the type `Diagnosis` came along. That names seven problems. Two
  of them are one to a person (`Unclear`), that the engine fails on the file and that this process
  finds damage which no check confirms, and the statement keeps them apart. An answer is every
  choice but `Nothing`, so also one that an earlier process has written down. No other contract and
  none of their functions changed.

It has to be approved.

## What no contract covers

That the last look was taken just before a replacement, and that `found` is what it has found.

That the I/O layer asks these functions at the right moment and does what they say, that it
compares the file and its log before and after a commit, that Turso keeps its promises, and that file locks
work. Tests cover those.

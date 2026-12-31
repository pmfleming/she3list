# Index of the contracts

**The contracts themselves are the `#[contract]` attributes in `logic/src/`.** They
hold each promise, in plain words and in Lean, and `tv` reads nothing else. This
page only says where to look and what changed since the first draft. If it
disagrees with the code, the code is right. For the state of each proof, ask the ledger:

```text
tv status            what is proved, and what waits for approval
tv explain <id>      one contract, its evidence and its history
```

| Contract | On | Draft |
|---|---|---|
| `store.commit.committed` | `commit::settle` | STORE-COMMIT-1 |
| `store.commit.rolled_back` | `commit::settle` | STORE-COMMIT-2, stronger |
| `store.life.usable_needs_ownership` | `lifecycle::usable` | STORE-LIFE-1 |
| `store.life.fenced_stays` | `lifecycle::apply` | STORE-LIFE-2 |
| `store.life.disabled_stays` | `lifecycle::apply` | STORE-LIFE-3 |
| `store.life.usable_only_when_prepared` | `lifecycle::apply` | STORE-LIFE-4 |
| `store.life.uncertain_is_unusable` | `lifecycle::apply` | STORE-LIFE-5 |
| `store.queue.accepted_fits` | `queue::admit` | STORE-QUEUE-1 |
| `store.queue.refuse_never_drops` | `queue::admit` | STORE-QUEUE-2 |
| `store.queue.admit_answers` | `queue::admit` | STORE-QUEUE-3 |
| `store.queue.turn_has_work` | `queue::next_turn` | STORE-QUEUE-4 |
| `store.queue.turns_go_round` | `queue::next_turn` | STORE-QUEUE-5 |
| `store.queue.busy_is_reported` | `queue::after_busy` | STORE-QUEUE-6 |
| `store.recovery.only_alone_replaces` | `recovery::open_action` | STORE-RECOVERY-1 |
| `store.recovery.only_unreadable_is_replaced` | `recovery::open_action` | STORE-RECOVERY-2 |
| `store.recovery.nobody_joins` | `recovery::open_action` | STORE-RECOVERY-3 |
| `store.recovery.first_opens_checked` | `recovery::open_action` | STORE-RECOVERY-4 |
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
| `store.directory.one_layout` | `directory::enter` | new, **not proved yet** |
| `store.directory.nothing_is_hidden` | `directory::enter` | new, **not proved yet** |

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

The other 25 say the same as the draft, as one proposition each. The two about
`directory::enter` came later, with the second storage layout, and wait for a proof.

## What no contract covers

That the I/O layer asks these functions at the right moment and does what they say,
that Turso keeps its promises, and that file locks work. Tests cover those.

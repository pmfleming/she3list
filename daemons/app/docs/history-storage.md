# Resource history

The history is in a file of its own, `$XDG_STATE_HOME/she3list/she3list.apphistory.db`
(`~/.local/state/she3list/` without that variable), which the crate
[`store`](../../../store/README.md) opens and checks. There are no copies of it. How it came there,
with the measurements and the tests, is in [the move](move-to-the-project-store.md).
Nothing is read from the files of earlier versions.

## Data

- `apphistory__resource_points`: primary key `(target_id, timestamp_ms)`, the start of the
  interval, one point as compact JSON without the fields that have their default value,
  and columns for the mean and the peak of the eight metrics that summaries are made of. A
  metric that is not available is NULL. The maps of capabilities are made for the points
  that are returned.
- `apphistory__energy_points`: the same key, with energy, source and confidence as columns.
- `apphistory__cursor_epochs`: one text for each application, which changes when stored points
  change.
- An index by time on both, for the age limits: 24 hours for resources, 7 days for energy.

Only buckets that are not finished are in memory: at most one of 15 s and one minute of
energy for each application. A pass stores the finished ones in one transaction, or in
several of 512 rows after a long gap. A bucket that was stored half, by a restart or a
correction of the clock, is read, merged and written as a whole.

Pages seek by application and time and decode only what they return. Summaries are made in
SQL over the whole window, weighted by duration. Energy is added up in SQL, and unfinished
minutes are added to it. A cursor names its point, and the epoch: retention does not end
newer cursors, a change to stored points does.

Once a minute the buckets of idle applications are stored. The store deletes old rows by
itself; a question never shows rows that are too old, also if they are still there. The
file does not become smaller, the space is used again.

## What is certain

What is stored survives a crash. What is not finished is lost with the process; an
ordinary end stores it.

A write either happened or it did not, or nobody knows. In the first two cases the daemon
goes on or tries the same rows again. In the third it opens the database again and looks
whether they are there. If they are not, it makes them anew from what is stored. Rows are
whole values and not increases, so nothing counts twice, and nothing of a file that was
replaced comes back.

Without the database measuring goes on and nothing is recorded. `applications.history` and
`applications.energyOverview` answer `daemon-unavailable` with the reason and never an
empty history. A wrong window or cursor is a `validation-error`.

One question or pass runs at a time. A pass after hours of standing still can take
several seconds, and questions about the past wait for it.

## If the file is damaged

The store deletes it and begins an empty one, at the start and while the daemon runs.
Nobody is asked, and the preferences, which are in another file, are not affected.
`applications.persistence` says in `parts` that it happened. The owner decided so on 31
December 2026: "Stored, not in backups."

Whoever wants a copy copies more than the `.db`: the last writes are in the file `-wal`
beside it. Stop the daemon first.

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

In memory are the bucket that is not finished and a minute of energy for each application,
and the finished ones of the last five or six minutes while nobody watches (see below). They are
stored in one transaction, or in several of 512 rows after a long gap. A bucket that was stored half, by a restart or a
correction of the clock, is read, merged and written as a whole.

Pages seek by application and time and decode only what they return. Summaries are made in
SQL over the whole window, weighted by duration. Energy is added up in SQL, and unfinished
minutes are added to it. A cursor names its point, and the epoch: retention does not end
newer cursors, a change to stored points does.

A pass also finishes the buckets of applications that have ended. The store deletes old rows by
itself; a question never shows rows that are too old, also if they are still there. The
file does not become smaller, the space is used again.

### Columns for the points, later

A point is stored as one JSON text, and nothing outside asks for that: on the socket it is
made anew. The preferences have columns already. What is known for the points (1 January 2027,
forty made-up applications, one point a minute):

| | The values of a point | A day in the file |
|---|---|---|
| JSON, as it is | 999 bytes (measured) | 88 MB (simulated) |
| A column for each field | about 280 bytes (estimate) | 45 to 50 MB (estimate) |
| A typed blob | 200 to 420 bytes (estimate) | 45 to 55 MB (estimate) |

- **Columns are the better choice.** The names of the fields are stored once and a zero takes
  about a byte. Summaries read the values themselves, so the sixteen columns `m0_value` to
  `m7_peak`, which repeat what is in the text, go away. SQL cannot read a blob, and it needs a
  format with versions of its own.
- **Measure first** how fast the engine writes and reads a row of some 85 columns: a batch of
  512 points, and a page of 1000. The tests in `src/history/measure_tests.rs` and
  `persistence_tests.rs` are a beginning. A day held up must still fit into transactions of 4 s.
- **Decide** what a new field costs: a migration that adds a column, or a history that begins
  empty. The graphs are those of a day, and the energy is in a table of its own.
- `payload.rs`, its test and the text in `tests/session/measure.rs` go with it.

## How often

All rates are constants in `src/rates.rs`. Reading the figures and keeping a point are two
things.

| | Nobody watches | Somebody watches |
|---|---|---|
| The figures of every application are read | once a minute | every 2 s |
| A point of the history is about | 1 minute | 15 s |
| The energy of an application is kept for | each minute | each minute |
| It is written to disk | when it is 5 to 6 minutes old, or before a question about the past is answered | when it is finished |

A question (`applications.query`, `history` or `energyOverview`) and a launch also make the
daemon read every 2 s, for 15 s, so that the live values are fresh. They do not change what
is kept: the launcher asks too, and shows no usage.

Distances between points are therefore uneven, and every point says how long it is
(`duration_ms`). The remainder of a minute in which somebody watched is kept finely, and a
point never crosses a full minute. So when the rate changes there is no gap and no second
point for the same time, and what a piece of a minute is never becomes coarser later.
Summaries weigh by duration, sums are split by it, and a page counts points and not time.
If the clock is put back by less than a reading is long, only the rest of that reading makes a
point. If it is put back further, some times have two points.
Energy goes to its minute at either rate, so the sum over the whole time is the same. Only that
is tested: a question whose window cuts through a reading can differ at the two rates, by the
energy of one reading at each end, which is a minute's at most.

### What it costs

**In the real process,** the release build with its own clocks and forty made-up applications
of seven processes each, on a busy computer (`measure_recorded_…` in
`tests/session/measure.rs`). The second column is the version before readings were joined,
when almost each one became a point of its own.

| For each hour | Somebody watches, not joined | Somebody watches | Nobody watches |
|---|---|---|---|
| Measured for | 75 s | 20 minutes | 11 minutes |
| Points of each application | 1872 | 240 | 60 |
| Between two points | -229 to 39 ms | nothing | nothing |
| Readings | 1680 | 1638 | 60 |
| Written | 178 MB | 39 MB | 4 MB |
| Processor time of the whole daemon | 109 s | 121 s | 10 s |

The made-up applications ended after 15 of the 20 minutes. So in the 20 minutes
the processor time is about 15 % too low (some 144 s by proportion), and what was written can
be a little too low; the points are right. The measurement keeps them alive now.

In the first 75 s it was 20 MB for each hour instead of 178 MB. More is written when the file
is larger, so these are the figures of a new file. Reading is most of the processor time while
somebody watches, and joining the points does not change that.

**For whole hours and days** the same is simulated, with readings that follow each other
without a gap (`measure_recording` in `src/history/measure_tests.rs`). The daemon's own code
is not optimised there, so its processor time is too high. "Before" is one reading a minute,
kept as four points.

| For each hour | Before, nobody watches | Now, nobody watches | Now, somebody watches |
|---|---|---|---|
| Points of each application | 240 | 60 | 240 |
| Written, first hour in an empty file | 46 MB | 9 MB | 84 MB |
| Written, average of a day | 75 MB | 21 MB | not measured |
| Processor time for storing, average of a day | 6 s | 3 s | 13 s, first hour |
| Transactions | 60 | 14 | 240 |

**A day in the file: 88 MB instead of 325 MB** (23 hours and forty applications, with the
energy and the indexes), if nobody watches. The file does not grow with longer use, apart
from energy, which is kept for a week.

Before, a reading once a minute was split into four points that said the same. That made the
file large; most of the writing came from the number of transactions, because each one
changes a page or more for each application. So four or five minutes are stored together. Before, a
question of the launcher also made the daemon store every 15 s, and now it writes nothing:
in 40 s with a question every 10 s it was 1.3 MB, and is 368 bytes.

**15 s stays the finer rate.** Reading every 2 s costs the same either way, and the live
values come from there. Points of 5 s would need three times the transactions, for charts
that show half an hour or more.

### What a panel has to do to be counted as watching

Watch the stream `applications.resources.changed`, **only while the usage can be
seen**. That is all.

1. When the panel becomes visible, it takes `another()` line from its `FrameLine` of
   `ui/client-gpui` and watches the stream with that.
2. The daemon reads at once and then every 2 s. After each reading the stream has a new
   state, the number of the reading. Then the panel asks for what it shows: `applications.query`
   for the live values. The history has something new every 15 s.
3. When the panel is hidden, it drops that line, and the watch ends with it. The other watches
   of the same connection stay.
4. If the panel is killed, or its connection ends, the daemon does the same by itself.
5. A panel that hangs, with its connection open, counts as watching for about ten minutes
   more: until events have filled the buffer of the connection and the next one has waited
   5 s, 568 s in the measurement. Then the daemon ends the connection. With lines of JSON it
   was 351 s: an event is smaller now, so more of them fit. The client of the shell reads
   whatever its panels do, so this takes a shell that stands still altogether.

A panel that goes on watching while it is hidden counts as watching: only the panel
knows that nobody sees it. `applications.changed` is no sign of watching, because a launcher
follows it all day. It also says nothing about new figures, only that programs, preferences
or the set of running applications have changed.

## What is certain

What is stored survives a crash. What is in memory is lost if the daemon is killed: up to
the last five or six minutes, or 15 s while somebody watches. An ordinary end stores it.

A write either happened or it did not, or nobody knows. In the first two cases the daemon
goes on or tries the same rows again. In the third it opens the database again and looks
whether they are there. If they are not, it makes them anew from what is stored. Rows are
whole values and not increases, so nothing counts twice, and nothing of a file that was
replaced comes back.

A batch that fails is sent again at each pass, and no new figures are recorded behind it. If
it failed at least three times in ten minutes or more it is given up, with an error in the
journal: up to 512 points are lost, and the history goes on. A full disk that is noticed
sooner costs a gap only.

Without the database measuring goes on and nothing is recorded. `applications.history` and
`applications.energyOverview` are refused with `Unavailable` and never have an empty history;
`applications.persistence` has the reason. A wrong window or a cursor of another application is
`Invalid`, with the name of the field.

One question or pass runs at a time. A pass after hours of standing still can take
several seconds, and questions about the past wait for it.

## If the file is damaged

The store deletes it and begins an empty one, at the start and while the daemon runs.
Nobody is asked, and the preferences, which are in another file, are not affected. In a few
cases the store would ask a person. If another version of the engine wrote the file and this one
cannot read it, the daemon answers itself after ten minutes, and the history begins empty too. If
the engine fails on the file every time, nobody knows whether it is damaged: the person can choose to
wait or to begin empty. Until they choose the second, the daemon keeps trying, without graphs, until the
last write was seven days ago, and begins an empty history then. See
[the move](move-to-the-project-store.md#the-question-about-the-history).
`applications.persistence` says in `parts` that it happened, and why. The owner decided so on
31 December 2026, "Stored, not in backups", and for the file of another engine on 1 January
2027.

If only the log beside it is missing, the file `-wal`, the database is sound and is kept. The
daemon goes on at once without the changes that were only in the log, and says so in the
journal and in `parts`.

Whoever wants a copy copies more than the `.db`: the last writes are in the file `-wal`
beside it. Stop the daemon first.

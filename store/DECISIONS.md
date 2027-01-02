# Decisions

What the plan (section 4) left open, what was chosen, and why. Turso means
version 0.8.4 throughout. Numbers were measured on 30 and 31 December 2026.

## Several processes on one file

This section is about the shared file. The default is a file for each namespace, see "Two
layouts". Everything here stays built and tested, so that a later Turso can be judged.

**Turso's multi-process mode alone is not safe enough.** `store-stress` starts
real processes that each write their own tables and read the others', kills them
with SIGKILL at random and starts them again. Afterwards it compares the file with
each worker's own record of what was committed.

| 0.8.4, 5 to 12 processes | Committed | Kills | Committed but lost | Engine panics |
|---|---|---|---|---|
| Bare engine, `synchronous=NORMAL`, 2 runs | 127,986 | 191 | at least 10 | not counted |
| Bare engine, `synchronous=FULL`, 2 runs | 48,849 | 177 | 3 | 2 workers |
| Bare engine and one lock of ours around opening and writing, 5 runs | 265,584 | 539 | 0 | 5 workers |
| This crate, 21 runs | 224,269 | 4,668 | 0 | 0 on a sound file |

In the runs with losses the integrity check still said `ok`: the rows were simply
gone. Upstream knows this (turso#11383, open, also on their main branch). The rows
of the last line exclude what a deliberately damaged file cost: 1,064 transactions
in four runs, all inside the window that the store itself reported. Most runs were
on a RAM disk, for the highest rate; two were on the real disk. The crate wrote
200 to 850 transactions a second, the bare engine 1,200 with `synchronous=FULL`.

So the crate has two locks of its own (`src/turns.rs`):

- **The write turn** (`she3list.write.lock`), exclusive: one opening, or one write
  transaction from before `BEGIN` to after `COMMIT`. The wait is bounded and
  retried at short uneven intervals.
- **The read lock** (`she3list.read.lock`): shared while reading, exclusive while
  the log is emptied. Turso frees a reader's slot in the wrong order (turso#7213,
  fixed after 0.8.4), so a checkpoint in another process can overlook a reader.
  Automatic checkpoints are off; the writer empties the log at 4 MiB if nobody
  reads, and insists at 32 MiB.

The holder of the write turn leaves a note in the lock's file. If it dies, somebody
who has the file open finds the note, at his next write or his next look (`poll`),
and cleans the shared index first, with readers kept out. Without that, a writer
killed while committing can make every later writer panic (turso#9005). Until it has
happened, no other process joins; see "Killed in a large transaction".

**How far to trust it.** Good enough for this project's few small writes, given
these locks, snapshots and services that work without a database. The evidence is
testing, not proof, and the multi-process mode is marked experimental by its
authors. The tests kill processes; they do not cut the power.

That trust was once misplaced: 4,668 random kills had found nothing, and then aimed
ones found three ways to lose or mix up committed data without a message (below).
They are closed, and nothing has been found since. But each was silent, and nobody
can say that there is no fourth. One file per namespace would remove the whole class.

### Killed in a large transaction

`store-stress large` kills a process that writes transactions of 1 to 31 MiB, two
times in three just after its COMMIT is on disk and before it counts. It does so
with others reading and writing, with a new process joining readers, with nobody
left, and again while somebody cleans up or joins. Five faults of Turso 0.8.4 matter
here. Each has a canary in `tests/turso_facts.rs`. The last three lost or mixed up
committed data in this crate until 31 December 2026, and none of them needs a large
transaction; a large one only makes the moment longer.

1. **Entries of a dead writer make the next one panic** ("shared WAL frame ids must
   increase monotonically"). This crate was not affected. The bare engine gets there
   by spilling pages of an open transaction into the log, which `cache_spill=OFF`
   prevents, or by a kill inside COMMIT, after which the note makes somebody clean up.
   With the clean-up switched off, 20 kills at 8 MiB gave 4 such panics.
2. **Connecting frees the reader slots of the same process** ("reader slot released by
   non-owner"), if that process read the log itself when it opened the file. The
   crate connected whenever it needed a reader, and panicked now and then.
3. **Connecting forgets what other processes committed.** If the same process was the
   first to open the file, it also replaces the shared index by its own, and the next
   checkpoint throws the others' commits away. One cold start after a kill and then
   an ordinary snapshot was enough.
4. **A process that joins makes the others read old pages.** It finds the dead
   writer's commit in the log, empties the shared index and builds it again. Whoever
   reads in those milliseconds sees two states in one transaction.
5. **If that process is killed as well, committed transactions are lost**: the index
   stays incomplete, and the next checkpoint copies what is in it and truncates the
   log.

The integrity check says `ok` after 3 and 5. What the crate does:

- **All connections of a process are made when it opens the file**, under the gate,
  the write turn and the read lock: four for reading, one for snapshots, one for
  writing. More reads at once wait. If one cannot be used again, the file is closed
  and opened again. One process opens a file once: a second `Store` on the same file is
  refused. With a file for each namespace, two with different namespaces are fine.
- **A process does not join while the note is there.** It waits until one that has the
  file open has cleaned up, at most `poll` plus `retry` (7 s) if they are well. If they
  are all stopped it waits for them, and says so.

| Transaction | Unfixed crate: kills of the writer | Runs that lost confirmed data | Panics | Fixed crate: kills of the writer | Lost, torn, panics |
|---|---|---|---|---|---|
| 1 MiB | 204 | 1 of 10 | 0 | 200 | 0 |
| 2 MiB | 202 | 1 of 10 | 0 | 196 | 0 |
| 4 MiB | 204 | 1 of 10 | 2 | 173 | 0 |
| 8 MiB | 183 | 0 of 10 | 7 | 131 | 0 |
| 16 MiB | 141 | 1 of 10 | 6 | 103 | 0 |
| 31 MiB | 68 | 0 of 10 | 0 | 65 | 0 |

The fixed crate was also killed 322 times while cleaning up and 259 times while
joining. Losses were seen only where a joining process was killed too. Four runs of
the unfixed crate at 16 and 31 MiB ran out of time without a result, and in one at 8
MiB a joining process reported damage that was not there.

**What one stuck process can do to the others.** The first and the last are tested
with SIGSTOP; the two in the middle follow from the design:

- Stopped inside a write: others' writes fail with `FileBusy` after `busy_wait`.
  Reads go on.
- Stopped while emptying the log, a matter of milliseconds: reads fail as well,
  after `read_limit`.
- Stopped inside a read: the log grows. At 256 MiB everybody closes the file once,
  and that waits for the stopped process.
- Stopped at any time while recovery is wanted: recovery waits for it. Replacing a
  file that somebody has open would be worse.

## Who recovers the file

The locks and the marker are how it works in the shared file. In a file for one
namespace the owner is always alone, and the rest is the same.

- Every process holds a shared *session* lock while it has the file open.
- Opening and recovering happen under an exclusive *gate* lock.
- Whoever meets damage writes a *marker* file. Everybody sees it within `poll`
  (5 s) and closes the file.
- Whoever then holds the gate and gets the session lock exclusively is provably
  alone. Only that process checks, and only that process moves or restores, **once a
  person has chosen that** (see "The person's choice").
- The first process to open the file always runs the complete integrity check.
- `logic/src/recovery.rs` has a test that explores every interleaving of three
  processes following these steps.

Smaller choices:

- A process whose alarms prove false three times gives up its own store instead of
  stopping the others again. In a file of its own there is nobody to stop, and nobody else
  who could say whether the file is sound: there the person is asked.
- A missing database is not a first start. It was there if its engine was written down, or
  if a snapshot or a begun recovery is left; then the person is asked.
- A recovery writes what was chosen and its report before it moves anything
  (`she3list.recovering`), and the report gets its final name at the end. So a kill in
  between loses neither, and the next process finishes it without another question.
- The main file is moved aside before its log, so an interruption cannot leave a
  database that opens without its last writes. All files of a set get one name plus
  their suffix, `she3list.db.unreadable-<time>-wal` for the log, because the engine
  finds a log by the name of its database. `she3list.db.moving` keeps that name until
  the last file has moved **and the report names them all**, so that whoever continues uses
  the same one and leaves none out. (Until 31 December 2026 a kill just after the move
  left the file in place but out of the report. A test with real kills found it.)
- Damage has to be found twice, each time with new handles, before a file is called
  damaged.
- What a restore may lose begins with the millisecond in which the snapshot was taken, not
  after it: a write of that same millisecond may be in it or not.

Turso trusts its shared index after a crash even if the log is damaged (turso#12615,
open). So a process that is alone deletes `-tshm` first, and Turso then reads and
verifies the log itself. If the end of the log is damaged, the transactions in it
are lost without a message; that is how SQLite logs work too.

## The person's choice

**Decided by the owner on 31 December 2026:** "When a daemon's database cannot be opened,
the shell tells the user and offers three choices: restore the last snapshot, start empty,
or wait. Nothing is replaced on its own." Before, the store moved an unreadable file aside
and restored the newest good snapshot by itself.

Now it closes the file, looks for the newest snapshot that passes its check, and puts a
question: `Namespace::broken()`, also in `health()`. `Namespace::recover()` takes the
answer. The README has the types and an example. How it was decided:

- **To wait is to do nothing.** The service runs on without persistence, across restarts
  too. There is no request for it and no deadline.
- **Once a person has been asked, nothing is replaced before he has answered**, whatever was
  laid down for damage: not when the file changes, not when the store looks again, and not at
  the next start. `she3list.<namespace>.asked` remembers that until the database can be opened
  again, under every setting, because the next version of the service may have another one.
  Nobody is asked before that file is written: on a full disk, for example, the namespace is
  `Unavailable`, and the reason says both what is wrong with the database and why there is no
  question yet. No choice could be carried out then either, because the report of a
  replacement has to be written before it.
- **He gets what he was told.** `Broken::deletes` says whether an empty start deletes the old
  file. The report of the replacement keeps that, and whoever finishes it does exactly that,
  also if the process was killed and the next version has another setting. What was kept for
  this reason in a namespace that by now may keep nothing stays until the next replacement.
- **`TryAgain` is for the person who has put the file back**, and never replaces a database
  that is there. It is also a later choice than the one before it: a replacement that was
  written down and has not touched the file is over then, also for the next process. One that
  has already removed the file is finished, because nothing is left there to look at.
- **Six problems, told apart**: `Missing`; `Damaged`, found twice by a complete check;
  `Unclear`, where the engine fails every time and the file may be perfectly sound;
  `ForeignLog`, where the log beside it is not its own and neither was read;
  `MissingLog`, where a complete check has found it sound and only its log is gone; and
  `OtherEngine`, where another version wrote it and going back may help. All of them offer
  the same three answers, because in each the person may know better. To a person a daemon tells
  `ForeignLog` as `Unclear`: what there is to do is the same, and `detail` says that it is the log.
- **The store looks again by itself** if the file has changed, and in an `Unclear`, `ForeignLog` or
  `MissingLog` case after pauses that double from `retry` to 32 times that, because each look
  reads the whole file.
  It never looks again at a file that was found damaged and has not changed.
- **Each question has a name**, `found_ms`, and an answer has to give it back. The question
  gets a new name when the file, what is in it, the problem or the snapshot to go back to is
  another one. So nobody replaces a file by answering a question that was about an earlier
  one, or about something else that was wrong with this one. Whether something else was written into the file is judged by its length and time.
- **The same holds after a kill.** The report of a replacement (`.recovering`) says which file
  it is about, by the same signs. If another one is there at the next look, the choice is over
  and the question is put again. That includes the new database, once it is in its place: if
  that is damaged, nobody has chosen anything for it yet.
- **The report is not trusted with paths.** It names what was moved aside, and a later choice
  may delete that. Only a name that the store itself gives is accepted: beside the database,
  its name, `.unreadable-`, a number, and nothing or the ending of a side file. The path is
  compared as it is written, and no directory is read or emptied through a link. Anything else
  in a report is left alone, and the reason in the report names it.
- **What was checked is what is opened, and what is replaced.** See
  [A file that somebody puts there](#a-file-that-somebody-puts-there).
- **A handle does not outlive the database.** A `Ready` that a service has kept is refused once
  the database was gone, even if it is back. Otherwise a service that has not noticed writes
  what it remembers into a database that it has never read. The handle survives only what
  queued work survives too: a short closing of the same file, after somebody else's uncertain
  write in the shared one for example. If another file is found at such a short closing, the
  handle is refused as well, and so is what was queued.
- **A question and its answer never part.** If other processes still have the shared file
  open, both stay until those have closed it, for as long as `open_wait`. If another process
  has taken the namespace, or uses another engine, no choice helps: the question goes away
  and whoever has answered hears why.
- **Done means that the namespace can be used**, not only that the file opens. A fence after
  an uncertain write, or a namespace that is switched off, is lifted then and not before, so
  a request that fails brings nothing back.
- **One answer at a time.** A second one hears `AlreadyAsked`. In the shared file every
  process has a question of its own; the first answer replaces the file, and the others
  find it sound and open it.
- **It is checked once more before it is replaced**, and opened if nothing is wrong. This
  holds for an empty start as well: to throw away a sound database is not a recovery. If that
  look finds something else than what was asked about, the answer is void (`store.recovery.an_answer_is_for_its_problem`), and the new question is
  put: whoever gives a file up because the engine fails on it has not said so of a sound one
  whose log is missing. The report of a replacement says what the answer was for, so this holds
  for the process that finishes it after a kill as well. It compares more than the problem: that
  the engine fails, and that this process finds damage which no check confirms, are both
  `Unclear`, and two questions.
- **To go on without the log is an answer that no person is offered.** `Namespace::go_on_without_log` is
  for a daemon whose data are worth no question. It sets a foreign log aside and opens the database if
  that is sound, and it goes on if the own log is missing. It never replaces a database. `TryAgain` is not
  enough for that: a person who has just taken the log away, or put the right one there, says so with it, and
  until then both files have to stay as they are.
- **What the file system refuses is no finding about the database.** If the store cannot take its
  files into use before the engine has read anything, for example because there is a directory
  with the name of one of the engine's files, the namespace is `Unavailable` with the reason and
  goes on as soon as it can. Nobody is asked, no answer is carried out, and nothing begins empty.
  An error while the engine reads the database stays `Unclear`, because a bad place on the disk
  looks like that too, and a person may want the snapshot then.
- **No directory is removed that the store has not made.** The only one it makes beside a database
  is the one for large contents, and only for a namespace that has the setting. Any other stays
  where it is, whatever is done to the database.
- **If a replacement cannot be finished**, because the disk is full for example, the
  question comes back with the reason and is tried again by itself; meanwhile something else
  can be chosen. If nobody was asked in the first place, nobody is asked now: the namespace is
  `Unavailable` with the reason, and it goes on as soon as it can.
- A request that comes while the store is just looking at the file is carried out after
  that look. At first it was now and then answered with it, unheard; a test found that.

The snapshot is only looked for when there is a question, because the check reads all of it.
The answer is kept until the snapshots change. When it is restored it is checked again.

## A file that somebody puts there

A person may put a backup in the place of the database at any moment: while the store runs, while
it checks the file, or while it replaces it. This is what the store does about it (1 January
2027).

- **Which file it is** is told by its number and the time when it was made. The number alone is
  not enough: ext4 gives a new file the number of the one that was just deleted, so `rm` and `cp`
  looked like the same file. Nothing can set the other time. Where a file system does not know
  it, only the number is left.
- **Between the check and the opening** the store also compares the length, the time of the last
  write and the time of the last change. After the opening, and before anything is written,
  deleted or used, it looks at the name once more. If anything is different it closes the file
  and begins again.
- **Before a replacement** the same comparison is made. Then the database is renamed, and only
  then, under the new name, where nobody puts anything, it is compared again and deleted or kept.
  If it is another one, it gets its name back. The next start does the same if the process is
  killed in between. So nothing is deleted or set aside that was not judged.
- **The log of another database is not read.** The engine reads whatever log lies beside the
  file, and put the rows of the old database over a backup without a word. `.engine` now names
  the database and the log that were opened together, and `.asked` how both looked when a person
  was asked. If the database is another one and the log is still that one, the store touches
  neither and asks. If the person then chooses anything but to try again, only the log is set
  aside, and the file is checked by itself. A log that the store does not know came with the
  file, and is read.
- **The same bytes are the same database.** When a person is asked, `.asked` also gets a digest of the whole
  database (SHA-256, `bytes`). If the file has another time or is another one while the question is open, the
  store reads it once more. With the same bytes it is the database that it was, and its log is its own: a
  `touch`, or a copy of the same over it, changed only its time, and cost it its log until 2 January 2027.
  Under `Copies::Never` that log was even deleted. To read the whole file costs as much as a check of it,
  and happens only once for a question and when the file looks different. If nobody knows the bytes (a question
  of an earlier version, or a file that cannot be read), a log is set aside and never deleted for that.
  One misjudgment stays: if no question was open and somebody puts the same bytes there as a new file, without
  the log, that is another database for the store. It asks, and where nothing may be kept the answer deletes
  the log, and with it the changes that were only there. `FileHealth::deleted_log` says so. The test
  `known_left_over_the_same_bytes_as_a_new_file_cost_the_log_where_nothing_is_kept` holds this as it is, not as
  it should be. To close it, the log would be deleted only where the bytes are known to be others; then a log
  that really is foreign stays for up to seven days under `Copies::Never` too. That is for the owner to decide.
- **A foreign log is kept for seven days.** Decided by the owner on 2 January 2027. It is renamed to
  `she3list.<namespace>.db.foreign-<time>-wal`, a name that nothing opens, because what is in it may
  be nowhere else. The store deletes it seven days after that time, by the clock of the computer,
  at a start, while the database is open and while a question about it is. `FileHealth::foreign_logs`
  says where each lies and until when, and `set_aside` has the names too. What the engine keeps beside a
  log (`-shm`, `-tshm`) is made from it and holds nothing else, so that is deleted at once. Nothing else
  is: if another log has the name of the first one by then, it stays and is looked at by itself.
- **A log is looked at again before it is moved.** Whoever puts a backup back copies two files, and the daemon
  of the apps answers about the log at once, so the right log may arrive between the judgment and the move. Until
  2 January 2027 that log was set aside, or deleted where nothing may be kept, with what was only there. Now the
  store compares the database and the log with the two that it has judged just before it moves the log, and again
  when that has another name and before anything is deleted. If one of them is another, the log stays or gets its
  name back, and the store looks at both from the beginning. That other name is not yet the one of a log that is
  set aside. It ends in `.parting-wal` and says that nobody has looked at the log there. If the process is killed
  then, the next start gives the log its name back before it looks at anything, and judges it like any other. So
  nothing is missing, also if the store never had this database open and could not know that it has a log. (Before,
  the log stayed set aside, and the store asked about it only if it had had the database open.) If yet another log
  has the name by then, the one that was taken away is set aside for seven days.
- **A clock that jumps deletes no log.** There is only the clock of the computer to say how old a log is, and
  the times of files are made with the same one. A computer without a battery begins far in the past until
  the network corrects it. So a log is deleted only if it seems to be between seven and thirty days old. If it
  seems older, or comes from the future, the clock was wrong then or is now: it gets the present time in its
  name, and the seven days begin again. So a log may stay longer, if the computer was off for a month.
  **A clock that begins in the past at every start**, and is corrected minutes later, neither deletes a log too early
  nor keeps it for ever. Both happened until 2 January 2027. For the first hour of a process, a log that comes
  from the future says that the clock is not right yet, and keeps its name and its time. (Before, its seven days
  began again at every start and were over only if the computer ran for seven days without a break.) If the
  clock is still behind after that hour, the time in the name is taken for the wrong one, and the days begin
  again. And if the last change in a log is younger than the time in its name, the clock was behind when it was
  set aside, because nobody writes into it after that: its seven days begin when the clock has passed that
  change. (Before, a clock that was ten days behind had a log deleted minutes after it was set aside.)
  **A correction while the store runs** takes no days from a log. The system also counts how long the computer has
  been on, without that clock, and the process that has a database open compares the two every few seconds, and
  before it deletes anything. If the clock has jumped ahead by a minute or more, each log that was not there when
  the process looked for the first time gets a name that is later by as much. One that this process has set aside
  so goes seven days after that, and not before. It does not matter how old the last change in it is, nor by how
  much the clock was behind. Two others can be among them: one that another process of the shared file has set
  aside since, and one that got its name after the jump and before this process noticed it. Their new time may be
  too late, and then their days begin again when the process has run for an hour. So they stay for seven days at
  the least, and for longer. A log that was there when the process began keeps its time, because nobody knows by
  which clock it has it. If it were made younger as well, a computer that is ten days behind at every start could
  keep it for ever. (Before the same evening the two clocks were compared once an hour. If the process ended
  within that hour, the log kept the wrong name.)
  **The rule that is left:** how old a log seems to be is the present time less the time in its name. So it goes
  too early by as much as the clock is later at the look than it was for the name, beyond the time that has
  really passed, if the process that looks is not the one that gave the name or did not see the jump. There are
  two cases. The clock was behind when the log got its name, and is right now: the process had ended before the
  clock was corrected, or in the seconds after that, another one had the database, or the computer was off. (If
  the last change in the log is younger than that name, the days begin again, as above.) Or the clock was right
  then and is ahead now. In both, a log that seems
  older than thirty days has its seven days again, and under a minute nothing is done. A log can also get such a
  name if it was set aside with the right clock: where the clock is still behind after the first hour, every log
  from the future gets its time. If that is so at every start, the days begin again each time. Two tests hold
  this as it is, `known_left_over_a_correction_that_nobody_sees_takes_days_from_a_log` and
  `known_left_over_a_clock_that_is_ahead_takes_days_from_an_earlier_log`. Against it there would have to be a
  second clock that goes on while the computer is off.
  A log cannot be lost by its new name: that never replaces another file, and whoever is killed meanwhile
  leaves it under one of its names.
- **Who deletes, deletes all of it.** Decided by the owner on the same day. If a person chooses to
  delete the database, every log that was set aside for it goes in the same act. If the question was
  about the log itself, that log and the earlier ones are deleted and the database stays if it is sound. A log
  that came after the question is set aside, because nobody has answered for that. A service that wipes
  deletes what `set_aside` lists. And with `Copies::Never` nothing that was set aside outlives its
  database: the logs go when that is deleted, and when another file has taken its place. If the store deletes
  one that lay beside the new file, it says so in the journal and in `FileHealth::deleted_log`, as soon as the log
  is away: also if the disk fails then, and the directory cannot be written. The store knows
  whose log it is by the log that it has written beside each database (`before` in `.engine`); one that it has
  never seen counts as one of the present database, and goes after seven days at the latest.
  `deleted_log` is told as soon as the log is gone, also if the new file turns out to be damaged and that is
  asked about first. It is kept in memory only: if the process ends before anybody has looked, the journal alone
  knows of it.
- **A log without which the store has gone on is never read again.** `.engine` keeps which one it was
  (`given_up`). If it comes back, the database has been written since, and the log would put old pages
  over new ones, so it is foreign, also if the database looks as if the two had been put back together.
  If it comes back before the store has opened the database without it, it is simply read.
  `FileHealth::without_log` says which of the two it was, so nobody has to guess from his answer.
- **An old log is known by what is in it.** `cp old-wal <database>-wal` writes into the file that
  is there, so which file it is says nothing. In a file of its own the store therefore notes
  after every commit, before the change is called stored, what the last frame of the log is and
  where (`she3list.<namespace>.written`). The sum in its head is made of everything before it, and of
  two numbers that the engine makes anew each time the log begins again. So a log with that frame
  was whole when that frame was written, and no older copy has it, neither of this log nor of an earlier
  one. The frame has to be there to its end: a log that somebody has cut, also inside the last frame, is
  not the one that was written. What the store does not look at is what comes before that frame. If that is
  damaged later, the engine stops reading there without a word, as it did before.
  If the frame is not there, the log is foreign; if the log is empty and should not be, it is missing. The note
  says when the log is empty, too, and after an orderly end every log with something in it is foreign.
  "Empty" means that no change is stored in it. The engine writes the beginning of a log, and the pages
  of a change, before the change is stored, and a kill at that moment leaves them there.
  It costs one small write for each commit, without waiting for the disk, and three that wait each
  time the log is emptied. What may be lost of it in a power failure makes it ask for less, so the right
  log always passes. The note is read as it is written, and not through a link: if one is there, nothing is
  opened, and the error names it.
- **What that does not see.** (1) The first commit after the log was emptied: between the moment
  before it and the moment when its end is noted, the store does not know how the log ends. If the
  process is killed in these few milliseconds, whatever log is put there then is read. It takes longer
  if that commit fails and the process goes on, as when a migration cannot be stored: then it is so until
  the next commit, or until the log is emptied again. (2) A kill
  between any other commit and its note: a copy that was made in exactly that state lacks at most the
  one change that nobody was told is stored. (3) After a power failure the last notes may be missing, so a
  copy from the last seconds before it may pass, without the changes of those seconds; if the first
  note since the log was emptied is missing as well, so may any. (4) If somebody writes over the
  database as well, the store takes the two for a pair that was put back together, as before. A new time
  of the database is enough for that, unless a question was open: only then the store knows its bytes.
  (5) The shared file: its log is that of several processes, and only its identity is compared.
  (6) The first start after an earlier version of the store, which has left no note. (7) A log that is
  damaged before its last frame (above). (8) A note that another program of the same user has deleted or
  written anew. Such a program can do worse directly.
- **After an orderly end there is no log.** With a file for each namespace the store empties it
  when it ends, if nobody is reading. So whoever stops the service, puts a backup there in any
  way and starts it again is not asked anything.
- **Nothing is confirmed in a file that has lost its place.** Decided by the owner on 1 January
  2027: the store compares its file before every commit. It looks which file has the name when a
  transaction has run and nothing of it is stored yet. If that is another one, or none, the
  transaction is rolled back, and the caller is refused with `Waiting(Recovery)`, which is what
  everybody hears when the store has found the same by itself. After the `COMMIT` it looks once more.
  If the file was replaced in between, the change is in a file that has no name any more or a new
  one, so the answer is `Uncertain` and the namespace is fenced. Only this second look makes "stored"
  true: the change was on disk in the database when the store looked, and whoever replaces the file
  after that replaces one that has the change. The first look alone would leave a window as long as
  the `COMMIT`. The second alone would be enough for that, but every change after a replacement would
  be uncertain, although it is known that nothing was stored.
- **The store also looks every `poll`**, 5 s by default, for a database that nobody writes to.
  Until it has looked, whoever reads gets the rows of the old file.
- **The log belongs to the file.** All of these looks compare the log as well, and in the shared file
  the index of it (`-tshm`). A commit is only in the log until that is emptied. If somebody deletes or
  replaces it, the engine notices nothing: it goes on writing into the log without a name, and so
  do all readers of the process. A kill or an orderly end then loses everything since the log was emptied
  last, and the next opening finds an older database that every check calls sound. In the shared file it
  is worse: a process that joins makes another log or another index, and what the two confirm
  overwrites each other. So nobody joins either, if the log or the index is not the one that the
  first process wrote into `she3list.engine`.
- **The engine is never taken for somebody else.** It opens the log once, cuts it to nothing in
  its place and never makes another one while the database is open. Its number and the time when it was
  made stay the same over all four kinds of checkpoints, copies, a second process, and closing and
  opening again (`the_log_stays_the_same_file`). The length and the times of the last write and change do
  not, so they are not compared.
- **What is in a deleted log is saved.** As long as the engine has it open, a checkpoint still puts all
  of it into the database. The store does that before it closes a file of its own, after an orderly
  `shutdown` as well, so nothing that was confirmed is lost. It does not if the database was written over
  since the log was emptied last: then it is no longer known what it would be put over. It does not in
  the shared file either, because others empty the log there too, so this cannot be told.
- **A log that is missing is a loss, and a person hears it.** An orderly end writes `emptied` into
  `.engine`, with how the database looked then. If the log that is named there is missing at the next
  start and nobody has written that, changes are lost. The database is checked, and if it is sound the store
  asks (`MissingLog`), also where damage starts empty by itself. This is a problem of its own, so that a
  daemon whose data are worth no question can go on without the changes by itself, and never takes it for
  a file that may be damaged. If the check fails or cannot tell, the problem is that, and not the log.
  `last_write_ms` says since when they are missing. To try again opens the database without them; a
  snapshot may be newer. That is so only for whoever was asked about the log: after another question,
  for example because the engine failed on the file, to try again is to look, and the look finds that the
  log is missing and asks. If another log with something in it lies beside the same database, neither is
  touched, and the store asks as it does about the log of another database.
- **Who joins others on the shared file** has not checked it himself. He compares it with the
  file that the first of them wrote into `she3list.engine`. If it is another one, he does not
  open it and asks for a check, for which everybody closes.

What is left:

- **The log deleted, and the process killed before it has looked.** That is at the next change, and
  otherwise up to `poll` later. Then nobody can save what was only in the log. The next start asks.
- **The log deleted after a kill, when nothing was missing.** Another program may have emptied the log and
  deleted it: `sqlite3` does when it closes a database. The store cannot know that, so it asks once.
- **Written into the log, or the log cut short,** without a new file. No look sees it, as with the
  database itself.
- **A migration** is not compared with the file at its `COMMIT`. It confirms nothing to anybody, and
  the first change after it is compared.
- **Written over while it is in use.** If something is copied into the same file, without a new
  one, neither look sees it. Garbage shows when the damaged part is read or when the
  file is checked the next time, at the latest when the first process opens it again. Until then
  the state is `Ready`. A sound backup that is copied over the database while it is in use is mixed with
  what the store writes. Stop the service first. With a file for each namespace the look before a
  commit could see a part of this at no extra cost: only this process writes into the database, and
  only when it empties the log (no change in 100 commits), so the time of the last change would tell.
  It would also take a changed name or changed rights for it, and it says nothing in the shared file,
  where others empty the log as well. This is not built.
- **Written over after a kill.** If the process was killed, nobody has been asked, and a backup is
  copied into the same file while the old log is there, the log is read into it. A backup that is
  moved there, or copied after the old file was deleted, is noticed.
- **The first opening after an update.** `.engine` of an earlier version does not name the two
  files, so a log that is left over is not noticed until the database was opened once. And it has
  not written `emptied`: if somebody deletes the empty log before the first start, the store asks once.

The small files beside a database (`.engine`, `.asked`, `.recovering`, `last-recovery`, `recover`,
`.moving`, and `last-attempt` of the snapshots) are lines of `name=value`, written under another
name, synchronised and renamed. They are not in the database because each of them has to be read
when the database cannot be. Each line is read into a type of ours, one that is unknown or cannot
be read counts as missing, and then the store asks or leaves a file alone. None of them is JSON,
and nothing would be gained by it: no other program reads them, and there is nothing nested.

## A namespace without copies

**Decided by the owner on 31 December 2026:** "The clipboard's file has no snapshots: a wipe
is a wipe, and a damaged history starts empty." The second half was changed at 17:15 on the
same day. Asked whether a damaged clipboard history is deleted or kept aside, the owner
chose neither: **"Ask me each time."** The daemon starts with no history, the panel shows
the choice (delete it, keep it aside, try again), and until the person has chosen nothing is
recorded and nothing is replaced. `Registration::copies` therefore has four values, and this
is what each of them promises:

| | `Snapshots`, the default | `OnlyDamaged` | `Never` | `AskEachTime` |
|---|---|---|---|---|
| Snapshots | every six hours, the last five | none | none | none |
| The database is found damaged or missing | a person is asked | starts empty, no question | starts empty, no question | a person is asked |
| Nobody can tell (`Unclear`, `OtherEngine`), only the log is missing or is another one (`MissingLog`, `ForeignLog`), or the new database is damaged too | a person is asked | a person is asked | a person is asked | a person is asked |
| Once he was asked, until he answers | nothing is replaced, also after a restart | the same | the same | the same |
| What starts empty by itself does with the old file | - | keeps it under another name | deletes it | - |
| `StartEmpty` | keeps the old file under another name | the same | deletes it | keeps it |
| `DeleteAndStartEmpty` | refused | refused | refused | deletes the old file, and what this recovery had already moved aside |
| `RestoreSnapshot` | if there is a good one | only if there is a good one from before | the same | the same |
| `TryAgain` | looks, and replaces nothing that is there | the same | the same | the same |
| A log beside it that is not its own | is set aside for seven days | the same | the same, but not longer than the database | is set aside for seven days, or deleted with `DeleteAndStartEmpty` |
| For | preferences, and all that is not listed on the right | data that can be lost but may be worth a look | data that can be lost: the usage figures of applications | the clipboard's history |

- **`AskEachTime` decides nothing in advance.** No look at the file, no restart, and no
  replacement that an earlier setting had begun gives the database up without an answer. Each
  start checks the file, finds the damage again and puts the question again, under a new name.
  What it offers is `Broken::choices()`, and that is exactly what is accepted.
- **The owner decided at 17:25 that the usage figures of applications** have a file of their
  own without snapshots, and start empty when damaged, without a question. `Never` and
  `OnlyDamaged` promise that as before.
- `RestoreSnapshot` is offered without the setting too, as long as there are snapshots from
  before. They are deleted once the database is open, and so are, with `Never`, the databases
  that were set aside. One exception: if a person was told that the old one is kept, and the
  setting became `Never` before the replacement had ended, that one stays until the next
  replacement.
- `Unclear` and `OtherEngine` ask a person everywhere. Nothing says that such a file is
  damaged, so nobody has decided that it may go. A service that has no way to show the
  question goes on without its data until the engine can open the file.
- A damaged database is replaced without a question once. If the new one is found damaged as
  well, the disk is the problem and not the file, and a person is asked.
- The copy before a new engine is still made, since it is what protects against an engine
  that spoils the file. It is deleted as soon as the new engine has opened the database, or at
  once if it cannot be read. If the engine can read it and still fails on the database, it
  stays while the person is asked, as something to go back to.
- Refused in the shared file: a snapshot there holds the data of all namespaces.

**A wipe.** What is deleted from a table stays in unused parts of the file until something
else is written there, and Turso 0.8.4 cannot clear it: there is no `secure_delete`, and
`VACUUM` in place is experimental. Overwriting a value before deleting it leaves parts of
long ones (`canary_deleted_contents_stay_in_the_file`). Only a new file is rid of it. The
owner decided on 31 December 2026 that deleting one entry of the clipboard need not go that
far, and that "Wipe everything" starts a new file. The store has no operation for that yet:
a new file is made only for a database that cannot be opened. And a damaged database that was
kept aside still holds the text, and so does a log that was: whoever wipes has to delete the files in
`health().set_aside` too. The store never opens them again, so the service may.

**Large contents.** `Registration::with_contents()` gives a namespace a private directory
beside its database, `she3list.<namespace>.db-contents`. The crate builds only what a service
could not do well itself: only the owner of the namespace gets it, it is moved or deleted
together with the database in one operation that survives a kill, and a restore leaves it,
because the rows of the snapshot may name its files. Writing, naming, counting and deleting
the files is the service's work. They are in no snapshot.

## Two layouts

`StoreConfig::files` says how namespaces are spread over files. **A file for each namespace
is the default; the owner decided so on 31 December 2026.** Services use the same interface
either way, except where they read another service's namespace.

| | `Shared`: one file | `PerNamespace`: a file for each |
|---|---|---|
| Files | `she3list.db` | `she3list.<namespace>.db` |
| Opened by | every process, Turso's experimental multi-process mode | the owner alone, Turso's normal mode |
| Kept apart by | five kinds of lock of ours, a note in one, a marker file, and rules for joining | the owner's lock, held as long as the owner lives, and behind it the engine's own; the read lock, for snapshots |
| Second copy of a service | runs, waits for the namespace, reads the others | the same, but has nothing to read; the message has the owner's process number |
| Reading another service's data | yes, in the same file | refused at once with `ReadError::OwnedElsewhere`: ask the owner over its socket |
| A damaged, deleted or replaced file | stops everybody until the last process has let go and a person has chosen; all go back to one snapshot | stops one service; only that one goes back |
| A service that hangs | can hold up everybody's writes, and any recovery | holds up nobody |
| One slow or large write | everybody waits for it, up to `transaction_limit` | only the same namespace waits |
| Snapshots | one, with all namespaces at one moment | one for each file, at different moments |
| Turso upgrade | all services at once | one service at a time |
| Faults of 0.8.4 that lost data without a message | three found, all closed by rules of ours | the three cannot happen: they are in the index that processes share |

Both layouts have the same checks, snapshots, recovery, retention, queues,
migrations, version rule and behaviour without a store, by the same code. A
directory has one layout, written down in `she3list.layout`. A process with the
other setting is kept out; otherwise it would start with an empty database and
nobody would be told.

**What a file for each namespace does not solve.** The engine is the same, with the
same checks: a changed letter inside a value is not noticed, a panic is no proof of
damage, and a power cut was not tried. Everything runs as one user, so a service can
still open another one's file on purpose.

**A trap that is closed.** `VACUUM INTO` reads without telling the engine (0.8.4). At
first the read lock was left out in the new layout, because the normal mode protects
its readers. The log was then emptied in the middle of a snapshot, which mixed several
moments and passed its check. The stress test found it. So the read lock is there in
both layouts, and `a_snapshot_is_of_one_moment` fails every time without it.

**Nobody reads beside the owner** (decided by the owner on 31 December 2026). A `Reader` for
a namespace that this process does not own gets `ReadError::OwnedElsewhere` at once, and a
bare engine is kept out by the engine's own lock (`only_the_owner_reads`,
`the_engine_keeps_strangers_out_as_well`).

**Consistency across namespaces.** With one file, a snapshot has all namespaces at
one moment, and after a recovery they fit together. With several files one of them can
go back by hours while the others do not. Nothing in this crate relies on that: a
statement that names two namespaces is refused, a transaction has one, and `Reader`
reads one. A service that stores the key of another service's row must already
expect that it is gone, because the other one deletes old rows.

### The owner's lock

`<namespace>.owner.lock` was there before. In the new layout it is taken before
anything else is touched, and kept while the file is closed and opened again.

- **An old process that is still dying.** The kernel releases the lock when the last
  thread is gone, so no write of the old process can follow. The next one waits a
  second for that and then looks again every `retry`.
- **Two copies.** One gets the lock. The other says who has it, tries again, and
  takes over when that one ends.
- **Somebody deletes the lock file.** The owner notices within `poll` and closes the
  file. Until then the engine's own lock keeps a second process out.
- That second lock is easily lost: it belongs to the process, and closing any handle
  of the same file drops it (`closing_any_handle_drops_the_engines_lock`). So nothing
  here opens a file that the engine has open.

### What was tested

The tests about behaviour run against both layouts (`tests/per_namespace.rs` includes
the four files). `store-stress` kills real processes and compares every file and every
snapshot with what each worker was told. In the new layout the next process also
starts while the old one is dying, before it is killed, and as two copies; the kills
are aimed at the moment in which a commit is in the log and nobody has been told, at a
snapshot being made, and at a restore. The transactions have 1 to 31 MiB.

| 31 December 2026, 5 workers or fewer | One file | A file for each |
|---|---|---|
| Large transactions: runs, kills of the writer | 24 runs, 298 | 36 runs, 1,014 |
| ... of those with a commit in progress | 297 | not counted in all cases; 551 of 574 where it was |
| ... with the next process started while the old one still existed | not tried | 428 |
| Kills of whoever cleans up, joins or restores | 238 + 85 | 97 while restoring |
| Kills that left half a snapshot | not counted | 350 |
| Random kills, with five ways to start again: runs, kills | 4 runs, 829 | 4 runs, 798 |
| ... transactions confirmed meanwhile | 43,330 | 152,224 |
| Damage to the live file: runs, kills, confirmed | 4 runs, 0, 7,186 | 4 runs, 293, 35,835 |
| ... transactions given up, all in the window the store reported | 866 | 809 |
| Finished snapshots compared as well | 68 | 208 |
| **Confirmed but missing, torn, or never committed** | **0** | **0** |
| Engine panics, workers that hung or failed | 0 | 0 |

These runs were made after the faults described here were closed. Half a transaction
in the log was rare in the new layout (5 kills), because uncommitted pages stay in
memory; `in_the_normal_mode_a_killed_large_write_is_no_trouble` makes that case on
purpose. What the dead writer had left was given to the bare engine 147 times in the
new layout and 72 times in the old one. It could be read each time.

Can the test fail? Without the report that outlives a kill, it finds "lost" data in
the first round. Without the owner's lock it still finds nothing in 62 kills with two
copies, because the engine's own lock holds.

Both layouts had a fault in the recovery that this found or would have found: a
process killed between putting the snapshot in place and writing its report took the
report of the loss with it. The report is now begun before anything is moved
(`she3list.recovering`), and whoever finishes the recovery finishes the report.

**Again on the new default, after a person chooses** (31 December 2026, 40 to 45 s each):

| | A file for each | One file |
|---|---|---|
| Runs, kills | 18 runs, 1,905 | 5 runs, 564 |
| ... of those while a snapshot was made, and while the database was replaced | 108 and 30 | not aimed at |
| Runs in which the live file was damaged | 3, and 106 times in the runs of `restore` | 1 |
| Transactions confirmed, in the 13 runs that counted them | 586,622 in 9 runs | 30,345 in 4 runs |
| **Confirmed but missing without a report, torn, or never committed** | **0** | **0** |

The workers play the person: they hesitate now and then, answer twice at the same time, and
take the snapshot. Beside these, `processes.rs` kills two processes that answer at the same
time, again and again while the database is being replaced: 108 times in every test run with
a file for each, 72 times in the shared file. The damaged file and the snapshot are there
afterwards, byte for byte, and what was chosen is finished without another question.

**What "sound" means.** A worker deletes its old transactions, so that the files stay
small, and keeps the last 2,000. `store-stress` can look for lost ones only among those: in
a long run a transaction that was lost early and without any other sign is not reported. A
torn transaction, one that was never committed, damage and a wrong question are reported
at any time. With `--keep` greater than what a worker commits nothing is deleted, and every
confirmed transaction is looked for. Then `present` is `committed` and `unsure_kept`
together in each line that begins with `judged file`.

**Kills while the log begins again** (2 January 2027). With `--aim log` every second kill is
aimed at a process that empties its log or stores the first change after that, because there
the note about the log is ahead of the log. Not every one hits, so the run says what the
killed processes left: `log=emptied, with pages` is a kill during the emptying,
`log=begun` one in the first change, `log=emptied, empty` came when the emptying was over,
and `log=ends` missed. The run before this was merged had `--aim log --keep 100000` for 120
seconds with a file for each, and `--keep 100000` for 40 seconds in the shared file, so that
it looked at every transaction. The test
`processes_killed_while_their_logs_begin_again_lose_nothing` is a short form of it and needs
a hit at both moments.

### What they cost

Measured with `store-stress measure`, both layouts in turns, on a computer with other
work to do. Only the first three rows differ by more than the noise.

| | One file | A file for each |
|---|---|---|
| File handles of a process with 1 / 3 namespaces | 7 / 9 | 5 / 15 |
| Threads of its own, 1 / 3 namespaces | 1 / 1 | 1 / 3 |
| Memory at rest, 1 / 3 namespaces | 19 / 19 MiB | 19 / 36 MiB |
| Start of a process that is alone, file of 14 / 58 / 233 MiB | 27 / 154 / 377 ms | 27 / 108 / 401 ms |
| Snapshot, file of 14 / 58 / 233 MiB | 0.1 / 0.9 / 2.8 s | 0.1 / 1.0 / 2.9 s |

The start contains the complete integrity check. With one file only the first process
pays for it, for all data together; with a file for each, every process pays at every
start, for its own data. Extra locks held while reading add a handle for each read.

**Large writes take the same time in both layouts.** What matters is the page cache.
Ten writes each, replacing rows; median and longest in milliseconds:

| Transaction | Rows | 1 MiB cache, one file | 1 MiB cache, a file each | 64 MiB cache, one file | 64 MiB cache, a file each |
|---|---|---|---|---|---|
| 1 MiB | 1,000 B | 27, 52 | 17, 54 | 13, 58 | 13, 40 |
| 4 MiB | 1,000 B | 107, 302 | 113, 631 | 60, 319 | 68, 294 |
| 8 MiB | 1,000 B | 426, 499 | 429, 528 | 237, 355 | 252, 342 |
| 16 MiB | 1,000 B | 1,180, 1,383 | 1,113, 1,286 | 333, 471 | 353, 592 |
| 31 MiB | 1,000 B | 4,265, 5,616 | 4,354, 4,823 | 375, 743 | 388, 708 |
| 1 MiB | 64 KiB | 4, 50 | 4, 6 | 3, 4 | 3, 4 |
| 4 MiB | 64 KiB | 97, 375 | 100, 201 | 20, 114 | 17, 33 |
| 8 MiB | 64 KiB | 351, 535 | 339, 420 | 33, 162 | 49, 228 |
| 16 MiB | 64 KiB | 1,193, 1,714 | 1,293, 1,683 | 117, 180 | 101, 243 |
| 31 MiB | 64 KiB | 5,631, 6,648 | 5,280, 5,918 | 96, 132 | 110, 350 |

These are several times shorter than the numbers of the round before (see "What works
in Turso"), when the computer was busier; expect both. A write of 31 MiB needs about
210 MiB of memory at its peak with either cache, because uncommitted pages stay in
memory anyway.

**The store leaves the memory allocator to the program.** Until 31 December 2026 it turned
on the feature `mimalloc` of `turso`, which replaces the allocator of the whole process, and
the tables above were measured with it. In a first measurement of the `app` daemon it had 60
MB of memory after the start with that feature and 39 MB without; and a program that has an
allocator of its own did not compile (`tests/allocator.rs`). Both side by side, on a RAM disk
and a busy computer, the medians of two writes in rows of 1,000 bytes in both layouts, in
milliseconds:

| Transaction | 1 MiB cache, `mimalloc` | 1 MiB cache, without | 64 MiB cache, `mimalloc` | 64 MiB cache, without |
|---|---|---|---|---|
| 1 MiB | 71 to 86 | 65 to 76 | 69 to 75 | 67 to 72 |
| 4 MiB | 360 to 370 | 389 to 411 | 251 to 287 | 259 to 296 |
| 8 MiB | 751 to 855 | 978 to 1,015 | 533 to 582 | 477 to 739 |
| 16 MiB | 2,357 to 2,753 | 4,333 to 4,567 | 1,035 to 1,135 | 1,035 to 1,099 |

So it helps only where a large write meets the small cache, which is what
`Registration::large_writes()` is for. The stress runs and the store's own tests take as
long without it, and their processes need less memory at the peak. A program that wants it
all the same names it itself.

**What to set**, in either layout (decided by the owner on 31 December 2026):

- For services with large writes (`clip`, `bar`'s agenda, `app`, `update`):
  `Registration::large_writes()`, a cache of 64 MiB for the connection that writes and a
  `transaction_limit` of 4 s. That is five times the longest time measured, and still below
  the default `busy_wait` of 5 s.
- Everybody else keeps 1 MiB and 1 s. With one, a mistake shows early as `TimedOut`; and a
  cache is memory that a service keeps once it has used it.
- The connections that read have a setting of their own, `StoreConfig::read_cache_kib`, 1
  MiB each. Before, one setting held for all six connections, and a service that reads a lot
  could have come to use 6 x 64 MiB.
- Namespaces of one process that share a file share the connection that writes, and the
  largest of their caches holds.
- In the shared file those 4 s are how long everybody else may have to wait. With a file
  for each they concern nobody else, and could be longer.
- With the defaults, 8 MiB is the most that fits into 1 s, and only while the computer
  is not busy.
- `update` may replace 1,024 observations of up to 512 KiB at once. That is far above the
  32 MiB allowance, which no cache changes. It has to be split or bounded.

### Who would have to change

- **`nm`**: `nm-daemon debug logs` opened the log database beside the daemon, also with
  `--follow` and after the daemon had ended. That has changed with the new interface of the
  network daemon: the command asks the running daemon over its socket, page by page, and with
  the daemon stopped it says so and shows no logs.
- **`update`**: the server behind `/run/nixos-update-observations.sock` reads the
  database beside short-lived commands that write it. Either that server does the
  writing too, or it waits its turn for the file.
- **`bar`** has several processes, but none was found that reads another one's store.
  `app` and `clip` have one process.

### Moving a store from one layout to the other

Nothing is deployed yet, so today the choice costs nothing. Later:

- **Shared to a file for each**: stop all services; take a snapshot; copy it into an
  empty directory once for each namespace, as `she3list.<namespace>.db`; change the
  setting. Each owner finds its tables (`a_copy_of_the_shared_file_serves_one_namespace`).
  The tables of the others stay in each copy, unused; removing them needs a small tool
  that does not exist.
- **Back**: there is no such trick, because rows of several files have to go into one.
  It needs a program that copies every table. None exists.

### Which one

**It was recommended, and then decided: a file for each namespace.** The three faults
that lost or mixed up committed data were all in one part of the engine, which its authors
call experimental, and all of them were silent, past the integrity check. They were found
after the crate had seemed safe. The new layout does not use that part. It also limits
what one bad file, one hanging service or one slow write can do. What it takes away is
used in two places, and `update` already has a socket for one of them.

The weakest point: **the evidence for the new layout is younger and smaller.** It was
written and tested in a day, its first version had a silent fault too, and the shared
layout has been attacked for longer. The normal mode is Turso's default and the shared
one is experimental, but that is an argument, not a measurement. And if services later
need to join their data, the shared file is the one that could offer it.

The price of keeping both: about 290 lines of code (without comments and tests) that only
the shared file needs, six canary tests, and the cases of the stress program for several
processes on one file.

### What the owner decided (31 December 2026)

**A file for each namespace**, "with the hope to combine them if Turso becomes reliable
on many writers and many readers". So:

- The layout with a file for each namespace is the default.
- The shared-file layout, its contracts and the canary tests for the engine's faults
  stay in the repository and stay tested. A canary fails when a release of the engine mends
  its fault, which tells how near combining is. No contract is retired.
- Combining later needs a program that copies every namespace into one file. It is
  written when the canaries go quiet.
- Nobody reads a file beside its writer. `nm-daemon debug logs` always asks the daemon;
  with the daemon stopped there are no logs. For `update`, the observations server
  does all the writing, and the short-lived commands send to it.
- The writing connection has a cache of its own, 64 MiB where a daemon writes large
  batches; the reading connections keep 1 MiB.
- A file that cannot be opened is never replaced by the store on its own. The shell
  tells the person and offers three choices: restore the last snapshot, start with an
  empty file, or wait. The store's side is built ("The person's choice"); the shell's is
  not.
- A namespace can do without snapshots, and its owner says what happens to a damaged one ("A
  namespace without copies"). For the clipboard a person is asked each time; the usage
  figures of applications start empty.
- Contents above 64 KiB of the clipboard will be kept as files beside the database, so its
  largest entries no longer need one large transaction. The store has the place for them;
  the rest is the daemon's work.
- Nothing is carried over from the earlier daemons' files, and there is no importer.

The application daemon is the first that uses the store, on a branch that is not merged yet.
The others still have stores of their own.

## Engine versions

- Turso and all its engine crates are pinned to `=0.8.4`; pinning `turso` alone
  lets Cargo put a newer engine underneath.
- `she3list.engine` names the version in use. A process with another version stays
  out while the file is open, with a message. The database keeps a history.
- A version that finds itself alone with another's file first copies it and
  verifies the copy (`...-before-turso-<version>.db`). If it cannot read the file
  it changes nothing, because that may be the version and not the file. It asks the person,
  and says that going back to the earlier version may help (`Problem::OtherEngine`).
- Canary tests in `tests/turso_facts.rs` pass while a Turso fault exists and fail
  when it is fixed. Each names the code to delete then. There is none for lost
  commits or simultaneous opening (turso#10114): both depend on timing. For those,
  run the stress test with `--layer engine`.

News in 0.9 (pre-release on 30 December 2026) that matters here: the reader slot,
the dead writer's leftovers and `VACUUM INTO` reading a proper snapshot are fixed;
`PRAGMA wal_autocheckpoint` is new. Not fixed: turso#11383. There is no
notification when another process commits (turso#7397 asks for one), and nothing
that makes ATTACH across files atomic was found.

## What works in Turso, and what does not

- **`VACUUM INTO` works**, in both modes, also while others write, and it refuses to
  replace a file. Two faults: it copies the state its connection saw last, so the
  crate reads something first and keeps the log from being emptied meanwhile; and it
  cannot take a path with a quotation mark, so such a directory gets no snapshots and
  a clear error.
- **The integrity check works**: every page overwritten in the tests was found. It
  does not find a changed character inside a value, because the file has no
  checksums. Nothing in this crate finds that either.
- **A timeout around the async interface interrupts nothing**: a statement runs to
  its end inside one poll. The crate uses `turso::core`, which can stop a running
  statement, on one thread for writes and on Tokio's blocking threads for reads.
- **A transaction cannot learn about new tables.** When another process has just run
  a migration, the first read inside a transaction fails with "Database schema
  changed". The crate looks at the schema outside the transaction and reads again.
  Writes are not affected.
- **The engine can panic**, on a damaged file and, on 0.8.4, on a sound one. So a
  panic is caught and never counts as proof of damage. Everybody closes the file, it
  is looked at up to three times with new handles, and if the engine still panics
  the file stays where it is and the person is asked (`Problem::Unclear`). Of 1,158
  damaged pages that were tried, 8 made the check panic every time. A panic during COMMIT is an
  uncertain write; the transaction may well be stored.
- **Large transactions are slow.** With pages kept in a cache of 1 MiB, the time grows
  with the square of the size: 4 MiB in rows of 1,000 bytes took 0.5 to 3.2 s, 8 MiB
  2 to 14 s, on a busy computer. In rows of 64 KiB, 8 MiB took about 1 s and 31 MiB 4
  to 19 s. `transaction_limit` is 1 s by default, so many transactions far below the
  32 MiB allowance are refused with `TimedOut`. A larger `write_cache_kib` helps: with 64
  MiB, 31 MiB in long rows took under 1 s.

- **An interrupted `VACUUM INTO` can take that for a busy file** if it has only
  just begun, and then tries again for as long as the connection waits for others, 5 s.
  Closing the database therefore ends that patience as well.

**Wrong or unworkable in the plan**: a shared file without locks of our own, as
above. "One writer, reads go around it" holds, except that nobody reads while the
log is emptied.

## Writing

- One thread per process and file writes. In the shared file, namespaces take turns, one
  job each.
- A time limit runs from `BEGIN`, not from queueing. `busy_wait` limits the wait for
  other processes.
- `COMMIT` failed or was not heard: **uncertain**. The namespace is fenced until the
  service calls `reopen()`. The file is reopened for all, and others continue.
- When the file stays busy, a `submit` in a drop-oldest namespace is queued again;
  everything else is reported.
- `synchronous=FULL`: a confirmed write is meant to survive a power cut.
- The file is compared before and after each `COMMIT` ("A file that somebody puts there"). To look at one
  file takes about 2 µs. Both looks are at the database and its log, so they take less than 9 µs of a commit,
  and less than 14 µs in the shared file with its index. Comparing the log as well made no difference
  that can be seen: 2,756 changes a second before and 2,810 after in a file for one namespace, 2,305
  and 2,216 in the shared file (RAM disk, busy machine, medians of 36 rounds of 1,000 changes each, in
  turns; half of the rounds lie between 2,400 and 3,100, and between 1,950 and 2,600). What the
  database alone costs was measured before that. On a RAM disk, where nothing waits for a
  disk, a small change takes about 250 µs: 4,177 changes a second without the looks and 4,082 with
  them in a file for one namespace, 3,265 and 3,298 in the shared file (medians of 44 rounds of 1,000
  changes each, in turns, 1 January 2027). That differs by less than the rounds among themselves, half
  of which lie between 3,500 and 5,500 in a file for one namespace. On an SSD under load there
  were 40 to 260 changes a second, and no difference can be seen (`measure_small_changes` in `tests/writer.rs`).
- The note of how the log ends ("An old log is known by what is in it") takes about 25 µs of processor time for
  a small change, which takes 290 µs without it (a file for one namespace, RAM disk, busy machine, tests without
  optimisation, medians of 40 runs of 2,000 changes each, in turns, 2 January 2027). It was 40 µs while the store
  asked the engine for the size of a page after every commit, which is a statement of its own; that is asked
  once for each opening. So 2,754 changes a second were stored, and 2,363 before that. The version without the
  note stored 2,708, which is no difference: half of the runs lie between 1,700 and 3,300. An earlier measurement
  (1,222 with the note and 1,551 without) compared only such rates. On an SSD, where a change waits for the
  disk, no difference can be seen: about 350 changes a second in each case, with 40 to 500 in single rounds.
- Uncommitted pages stay in memory (`cache_spill=OFF`), so a transaction has a byte
  limit, 32 MiB by default.

## Namespaces

- Tables are named `<namespace>__...`. A check of the SQL text enforces it. It
  guards against mistakes, not against a hostile service: they all run as one user.
- Migrations are SQL only and run in one transaction. Each must stay inside its
  namespace, which is verified by comparing the schema before and after.
- Deleting old rows happens in transactions of its own, so a table may exceed its
  limit by a tenth, plus one transaction, for a moment. A service's write never
  fails because of old rows.

## Proofs

- **What is proved is `logic/` alone**, by contracts on its functions that hold for every
  input, in the Lean model that Charon and Aeneas make of the code. The locks, the engine
  and the code around `logic/` are tested. Of 43 contracts, 25 were proved and say the same
  as before; 4 were proved and now say something else; 14 are new. The last eighteen **are not
  proved**, and some of the 25 have to be checked again because the code under them changed.
  [SPECS.md](SPECS.md) has the list.
- **The ledger of proofs and approvals** will be a tracked file in this repository, beside
  the contracts, changed only by commits that the owner makes or approves (decided by the
  owner on 31 December 2026, 17:18).
- **The contracts are attributes on the functions.** `tv-contract` is a macro crate
  that returns each item unchanged: the Lean model is the same with and without
  the attributes, and `logic/` still has no run-time dependency.
- **Overflow checks are demanded, not only set.** Cargo reads profiles from the
  workspace root, so a crate cannot turn them on for itself. `store-logic` asks the
  compiler and does not compile without them, in any workspace or profile.
- **The review cards are in `verification/cards.txt`.** A card explains; it is not evidence.

## Not included

- **Import.** Nothing is carried over from the earlier daemons (decided by the owner on 31
  December 2026). The crate never touches their files.
- **Deleting rejected files.** They pile up until somebody removes them;
  `health().set_aside` lists them. The exceptions are a namespace that may keep nothing, and
  logs, which go after seven days.
- **The program that copies every namespace into one file.** Wanted if Turso becomes
  reliable there; not now.

## Open

- An operation that starts a new file on request, for "Wipe everything" ("A wipe").
- The owner decided on 31 December 2026, 17:21, that `store.queue.turns_go_round` is stated for
  many turns. The new statement is `store.queue.nobody_is_passed_twice`. It is proved,
  and its wording waits for the owner's approval; until then the old one stays beside it.
- **Full-text search** and other experimental engine features.

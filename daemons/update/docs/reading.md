# What the session reads

`update-daemon` runs as the person and changes nothing of the system. It reads what root and
the rebuild scripts write down, and starts `update-worker read` for what only the worker
knows. The types and their meaning are in [`api/update`](../../../api/update/src/lib.rs); this
is about what they do not say.

**What root has written down.** `/run/nixos-update-observations.sock` answers everybody on
this computer, whoever they are: the runs, the last job of each kind, the releases, the two
settings of the builds and the last build by itself. The file of it is readable for everybody
too, so a rule at the socket would keep nobody out. It has versions, paths in the store and
short texts of errors, and no log and no key. Nobody can change anything there or name a file
or a query. [`may_ask`](../src/connection.rs) has this rule beside that of the two sockets that do
change something.

**After an installation that changed the api** (`api/update` or the core of the framework)
root's programs are from another build. After any other one root answers as before, and none of
this is so. That root says so is the only sign of it, and it is not taken for an error: `UpdateState::awaits_restart` is true, and
there are no jobs, no problems and no runs of the worker until the session is a new one. The
rebuilds by hand stay, because nobody has to ask root for them. An old answer is not shown for
a new one: whoever hears first that root is another build makes this daemon look again, and who
watches is told. Without that the finished update would look like one that was cut short. How it
ended is told after the restart. One that is under way or was really cut short has left its
journal, which the worker of this session can see: then the overview has its usual report, with
`pending_transaction`, and the problems.

**Watching.** A watch on the folders covers atomic writes without reacting to its own reads.
Changes within 75 ms are one look, and a change during a look makes another one. Device and
inode of the folder are checked before each look, so a folder that was replaced is watched
again; a missing one is watched through its nearest parent. Errors and overflow lead to a new
watch, after two seconds when none can be had, and there is a look every
15 minutes in any case, and each minute while something runs. Boot identity and start time of a process keep a run that crashed, was restarted or had
its number used again from being active for ever.

**The overview.** The worker has 3.5 seconds for its report and the overview 4.5 altogether.
When there is no report the history and the unsolved problems are there all the same, with
the reason. A report is used again for 5 seconds as long as nothing changed, a failure for 2.
That something is missing says so and is never taken from an earlier run.

- The Git part describes only the local repository of the configuration: nothing is fetched,
  and the time is that of the look. It has 750 ms. Without an upstream, or with a shallow
  graph, the distance is unknown.
- How an AI tool compares with its release is worked out again each time, from receipts,
  release and packaging. That a job succeeded does not say that a tool is new.
- What is installed comes from the manifest of the active generation: what NixOS and Home
  Manager declare, not what a profile of a vendor has. A missing manifest is unknown and not
  an empty list.

**Problems.** At most 50 that nothing has solved, and how many there are. A later success of
the same component solves an earlier problem, and the record of it stays as it was. A hold, a
run that was cancelled, or one of the same second solves nothing.

**The history.** Filters come before pages and counts, and after what was solved is known.
`run_id` passes over filters and words. `retain_through` is how long a page would have to be
to have the runs of `anchor_ids` in it, or 0. The caller keeps the same anchors for all pages.
A cursor holds for one content, one filter, the same anchors and the same dates; otherwise the
answer is `NoHistory::Changed` and the history is as it was.

Words are searched without regard to case, and all have to be there. Dates are those on which
a run began, in the time zone of the daemon: `today`, `yesterday`, `YYYY-MM-DD`, `on:DATE`,
`since:DATE` with the day and `before:DATE` without it. A date that does not exist is refused
and does not widen the search. A cursor with `today` in it ends at midnight.

**Notifications.** Each outcome is told once, also after this daemon was started again. An
explicit rebuild is told also when it changed nothing; a check of the timer is not. Old
successful runs are not told all at once after an installation. `BAR_DAEMON_UPDATE_DESKTOP=0`
turns it off.

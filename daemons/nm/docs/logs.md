# Daemon logs

The daemon stores its log events in an embedded Turso database,
`$XDG_STATE_HOME/nm-daemon/logs-turso-v1.db` (normally `~/.local/state/nm-daemon/`).
They survive reboots. There is no remote service.

```sh
nm-daemon debug logs --since 30              # the last 30 minutes
nm-daemon debug logs --level warn
nm-daemon debug logs --grep "portal launch"
nm-daemon debug logs --follow
nm-daemon debug logs --json                  # one object per line, for jq
```

The command asks the running daemon, over its socket. **With the daemon stopped there are no
logs to see:** the command says `nm-daemon is not running` and ends with status 1. Nobody
opens the database beside the daemon. Times are UTC.

`--follow` prints new records until Ctrl-C, or until nobody reads its output. The daemon has
to run when the command starts. When it stops later, the command says
`nm-daemon has stopped. Waiting for it to start again.` on stderr, connects again by itself and
carries on after the last record it has seen: nothing twice, and also what the old daemon
logged while it ended. It gives up, with a message and status 1, when the daemon that comes
back cannot give its log: one from before `daemon.logs` (`Restart it.`), or one that logs into
a text file.

## Reading as a program

The method `daemon.logs` gives one page, oldest record first:

```json
{"op":"call","id":"1","method":"daemon.logs","params":{"level":"warn","limit":100}}
```

```json
{"logs":{"more":true,"newest":812,"records":[{"id":812,"timestamp_ms":1762000000300,"run_ms":1762000000000,
  "level":"warn","target":"nm_daemon::connect","message":"…","fields":{"ssid":"Example"},"cut":false}]}}
```

- Without a cursor it has the newest records. `before` with the first `id` of a page gives the
  one before it. `after` with `newest` gives what came since, which is how to follow.
- `newest` is the last record that the daemon looked at, matching or not, so nothing is
  searched twice. When it is less than your `after`, the log was started anew: begin at 0.
- `more` says whether there are others in that direction. Go by it and not by the number of
  records: a page has at most 500 and stays below 1 MiB.
- A record of more than 64 KiB comes without its `fields` and with the first 8 KiB of its
  `message`, and `cut` is true.
- `since_ms`, `level` and `contains` choose, as the options of the command do.
- A daemon that logs into a text file refuses with `not-found` and names the file.

## Data

Table `logs`: `timestamp_ms`, `run_ms` (when that daemon started, which tells
restarts apart), `level` (1 error to 5 trace), `target`, `message`, and `fields`,
a JSON object of the event's values.

Records older than 14 days, and all but the newest 200,000, are deleted about
once an hour. The files are private to the user. Logs name networks, access
points and probe URLs, never secrets: redact them before sharing.

## Writing

One thread owns the database, and reads it for `daemon.logs` too, so a page has what was
logged just before. It reads in steps of 10,000 records and writes in between, so a long
search does not hold it up. It sleeps until something is logged and writes in
batches of up to a second, so an unclean exit can lose the last second. Logging
never blocks the daemon: if the queue fills, records are dropped and counted in
a warning.

If the database cannot be opened or written, the daemon warns in the journal and
logs to `$XDG_RUNTIME_DIR/nm-daemon/nm-daemon.log` until its next start. It never
repairs or deletes a file it does not recognise. To start afresh, stop the daemon
and move `logs-turso-v1.db` and the files beside it away.

`NM_DAEMON_LOG` sets what is recorded (default `nm_daemon=debug,warn`). Routine
polling is at `trace`. `--log-file` or `NM_DAEMON_LOG_FILE` writes a text file
instead of the database. Commands other than `daemon` always use a text file.

# Turso observation storage v1

The pinned engine is turso =0.8.4, Syscall I/O, multiprocess WAL, synchronous FULL.
An exclusive producer lock bounds writer admission to two seconds; database busy
waiting is bounded to 500 ms. Readers open existing databases logically read-only and never
initialize schemas, migrate sources or obtain mutation locks. Database identity
and schema version must match. Files and sidecars reject symlinks, special files,
foreign ownership and group/other writes, including Turso's `-tshm` sidecar.
Cross-user system reads use the [fixed observation reader](observation-reader.md):
Turso needs an owner-writable coordination mapping even for read-only queries.
The system service can write that mapping only; its database and WAL are mounted
read-only. Public system observations are 0644;
user observations are 0600. Privileged approval/journal/hold state is excluded.
Orphaned WAL/shared-memory files block database creation; restore the matched
database and sidecars instead of discarding recovery evidence.

System updates-turso-v1.db contains bounded validated runs with indexed identity,
lane, start/retention timestamps and running state; latest jobs are committed in
the same transaction. Release observations are keyed by validated source identity.
Namespace markers distinguish a completed migration (including an empty cache)
from one that was never begun. Corrupt/newer databases never trigger a silent
fallback to old observations. History keeps 90 days/1,000 terminal runs plus live
processes; abandoned running records do not evade retention.

Nothing is imported from files of earlier versions. They stay on disk untouched, and
nothing reads them. Publication failures cannot change a verified deployment outcome.

User notification cursor/incident bookkeeping uses update-session-turso-v1.db.
Manual rebuild completion is imported under the reporter's history lock into
nixos-rebuild/manual-turso-v1.db by update-ledger. Source reports are retained;
live PID markers and bounded private log bytes remain files. Manual provenance
never establishes privileged deployment authority.

Never copy a live database file without its WAL, or delete approvals to make a rollback
pass. Migration commands and read APIs never activate a system generation.

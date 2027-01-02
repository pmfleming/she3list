# Public system observation reader

The user session service and the unprivileged `update-worker status` and `read` read
system Turso observations through `/run/nixos-update-observations.sock`. Producer
reads and user-owned manual and notification stores remain local. Shelllist and
bar-daemon acquire no filesystem access and no privileged update actions.

The system socket is root-owned, mode 0666, Accept=yes. Each connection starts
`update-observation-reader`, a separate executable with no command arguments.
It uses the embedded system state directory, which must match the fixed public
store `/var/lib/nixos-delayed-updates-v2/updates-turso-v1.db`. Requests cannot name
paths, SQL, arbitrary namespaces, journals, logs, credentials or update actions.
Public observations are available to all local users, as their prior 0644 file
policy intended. Clients verify UID 0 with SO_PEERCRED before sending a request.

A request is `History`, `Jobs`, `Releases` (the cached application releases), `Builds`
(whether the computer builds by itself) or `Background` (what became of the last build that it
began by itself). Anything else fails, and so does a caller of another build. A
reply is one frame with the typed answer or a typed refusal. The limit is 96 MiB,
including history's existing 1,128-record ceiling. No query parameters or mutation
operations exist. The service does not initialize or migrate schemas, acquire producer
locks, invoke workers, evaluate flakes, fetch upstream data or authorize deployment.

Clients use nonblocking socket admission and a two-second exchange deadline.
Systemd limits each connection to three seconds, eight concurrent connections,
256 MiB and 16 tasks. The service has no capabilities, no network, no home access,
no privilege escalation, and a read-only filesystem except the existing
`updates-turso-v1.db-tshm` coordination file. Turso 0.8.4 requires that writable
mapping even for logically read-only queries. The database, WAL, producer locks,
approvals and transaction journals remain read-only. A missing coordination file
is not created by the sandboxed reader; a producer must establish it first.
Sidecar validation and producer permissions include `-tshm`.

The service validates directory/file ownership and schema before reading. A missing
namespace has nothing in it; an empty one is authoritative. Corruption, permission
failures, missing service, incompatible protocol, resource limits and timeouts are
explicit errors, never reasons to silently show older observations as current. No
observation failure authorizes retry or repetition of a deployment. Manual records
can still be shown alongside an explicit system-history error.

Deploy the matching worker/session package and system socket/unit together through
the normal NixOS rebuild workflow. Restart the user update daemon as that workflow
already does. No chmod, shared-writable database, history deletion or migration is
needed. Standalone source validation is not deployment.

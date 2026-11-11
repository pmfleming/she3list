# Update ownership and migration contract

update-daemon owns update orchestration, recovery, release observations, manual
rebuild reporting, history queries, incident reconciliation, notification policy,
and update service definitions. shelllist-update-status owns the public read DTOs.
The session service and privileged finite workers are separate executables and
security principals within this project. A [fixed system read service](observation-reader.md)
bridges public Turso observations without exposing update actions or private stores.
Read requests never check upstream,
install, approve, retry, recover, or modify privileged state.

The read API retains updates.refresh, updates.getOverview, updates.queryHistory,
updates.readLog and updates.changed. History retains run identity, ordering,
local-calendar search, exact-run lookup, query-bound revision cursors, bounded
logs, malformed-source diagnostics and manual/worker provenance. Public facts
never authorize deployment. User reports cannot establish privileged approval.

bar-daemon may forward transport and provide generic desktop infrastructure, but
must not interpret update files, query the database or decide update outcomes.
Shelllist owns presentation, translation, keyboard transactions and bounded view
caching; it does not compute update eligibility or reconcile incidents. Host
configuration supplies machine policy through update-owned Nix module options.

Turso stores queryable observations behind this API. System and user ownership
remain distinct. Existing transaction journals, approvals, holds and profile
receipts retain their recovery authority. Database failure must not misreport a
verified deployment or trigger its repetition. No read path initializes or
migrates privileged storage. Migration retains legacy inputs and is restartable;
downgrade stops writers and exports committed observations before switching.

Stages: (1) API/ownership, (2) move implementations and tests, (3) session service
and privilege boundaries, (4) Turso/import/export, (5) consumer cutover, (6) full
qualification. Commit affected repositories after each stage. Test evidence
belongs in tests/. Never use ignored docs/ as a packaging input.

# Rust migration

No stage activates services or pushes to GitHub. Local commits are migration checkpoints.

1. **Foundation**: native durable writes/locks, strict jobs/status, cancellable process-group supervision. Existing Python/Bash packaging remains active until parity tests and native effects are complete.
2. **AI effects**: native Git staging, lock selection, profile checks/builds and notifications.
3. **System effects and packaging**: native quarantine/approval/transaction recovery; immutable packaged configuration; regression tests and documentation.

Security requirements:
- Never execute Git or shared source-inspection helpers with root privileges against user-owned repositories.
- Reject unsafe snapshot paths/links and write staged lockfiles without following symlinks.
- Treat inspection errors as errors, not clean baselines.
- Persist the verified revision before effects; never approve a later HEAD.
- Journal original approval metadata and restore it on rollback.
- Fsync journals before effects and clean the entire command process group, even after its leader exits.

External host-provided local-source and rebuild-manifest helpers remain integration dependencies. They are not part of this repository's language migration. Native source safety checks must not rely solely on their Git status results.

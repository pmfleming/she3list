# Atomic daemon Wi-Fi status observations

This is about `wifi.status` only. It is not rollout, startup, crash, performance,
prompt-lifecycle or other-stream approval.

## Producer contract

Daemon `wifi.status` reads and the replacements of the stream `wifi.status` contain the
same type, `Observed { at: Publication, what: StatusReading }`. `Publication` is
`{ epoch, revision, previous_epoch? }`. `StatusReading` is `Available` with the existing
`WifiStatus`, or `Unavailable`. An unavailable observation is not
an inactive link, powered radio, successful connect, or terminal operation result.
Before any accepted observation the frontend has a null/loading value.

One runtime-owned `StatusObservations` serializes actual NM captures from both
read and watch workers. Capture begins with an invalidation generation. NM
signals and owner changes invalidate independently of a blocked capture. A
capture invalidated in flight returns conflict and neither publishes nor consumes
a revision. Unique-NM-owner checks surround successful observation; old scoped
reads cannot become replacement-owner facts. The payload and publication identity
are committed under one state lock. Delayed delivery retains that captured identity;
reads never stamp cached or earlier worker output as newly observed state.

Unchanged payloads keep their identity. Full replacements may skip revisions.
Revisions are positive integers at most `2^53-1`; exhaustion starts a fresh opaque
UUID epoch at revision 1 and retains `previous_epoch` throughout the new epoch so
coalesced delivery can verify lineage. A daemon/runtime restart has a new epoch;
transport-generation routing must retire the previous lifetime before a new
baseline. These are domain observations, not delivery sequences or owner-private
operation revisions. No collection cursor or connect outcome is borrowed.

The previous independent one-second RPC status cache is removed. An explicit
read always attempts a fresh capture, repairing a quietly lost final replacement.
The status gate may serialize competing reads; no latency or load improvement is
claimed. Existing best-effort private status-cache persistence is retained, not an
NM settings write. Shared status refresh is queued even when NM is absent, allowing
ordered unavailable state. Other shared payload demands retain their own existing
behavior and are not certified by this status clock.

## Consumer and convergence

The consumer keeps the `Publication` of the state that it accepted, and compares it before
observable UI publication. An observation with missing/malformed availability, clock, radio
flags or required parts consumes no revision: it cannot be read as an `Observed`, so it is
no message and no consumer gets it. Duplicate/older/unrelated
epoch observations cannot replace accepted state. The `Publication` is kept before
the state is shown, so reentrant newer delivery cannot be rolled back by the
outer publication. Unavailable and transport retirement clear the shown status;
no powered-radio or power-toggle target is inferred from absence. Unavailable
status does not run the existing known-power-off scan cancellation/draft-close
path, and restoration never starts a scan. Status-read success/failure does not
resume a queued scan intention; a new scan requires the existing explicit intent.

Quiet final loss is repaired by an explicit read, ordinary Refresh, view warmup,
transport-ready baseline or status gap recovery. There is no periodic background
liveness promise: a permanently quiet bar can retain its last valid observation
until one of those triggers. Only one such recovery read may be outstanding;
failed reads need a later trigger, not a retry/effect loop. An answer or a state carries
the number of its call or watch on its own connection, so those of retired requests,
watches and connections never reach the domain consumer.

Radio mutation receipts retain their acknowledgement/message but no longer
synthesize observed state. They request a separate authoritative status read.
These status reads/recovery never connect, scan, answer/reopen a secret prompt, launch a portal,
write NM settings or infer that accepted connect/cancel work finished. They do not
renew mixed SecretAgent/health/status observers or the independent collection.
Captured prompt IDs/drafts and owned-connect revision/cancellation/retention guards
remain with their existing owners.

## Evidence and open contracts

`src/daemon_status/observation.rs` covers unchanged/unavailable observations,
invalidation during a held read, concurrent captures and rollover lineage.
`src/daemon/session_tests/reads.rs` uses a real private socket and D-Bus and scripted NM
state to compare read/watch identities and recover a quiet source change without
activation/settings/probe effects. No hardware or host activation is used.
`a_state_without_a_clock_is_no_message` in `api/nm/tests/meaning.rs` covers the revisions
and epochs that there are not.

Still open: atomic `network.connectivity`/`network.inventory` reads and watches,
private prompts, statistics discontinuities, non-connect terminal outcomes,
existing generic non-status gap fallbacks that may request a cache-refresh scan,
filtered health, daemon OS-process crash, broader retained-client/mismatch cases,
sustained load, matched release measurements and packaged startup/upgrade/rollback.

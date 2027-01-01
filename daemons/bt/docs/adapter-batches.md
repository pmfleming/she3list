# Submitted adapter-setting patches

`UpdateAdapter` takes the opaque key of an adapter and `AdapterChanges`: an alias, a
discoverable timeout and a pairable timeout, each of them optional. At least one has to be
there, and the alias must not be empty; zero is a valid timeout. What breaks a rule is refused
before any setter is invoked. Hardware availability and BlueZ validation remain authoritative
at execution.

After validation an owned, non-cancellable worker executes the supplied settings
in alias/discoverable-timeout/pairable-timeout order. It holds one adapter-setting
gate across the sequence and final snapshot. Single `OperateAdapter`
requests use the same gate; different adapters remain independent. Dropping the
caller does not abort the worker or release its gate early; the end of the daemon does, and
then the caller hears `Unconfirmed`. Power changes,
external BlueZ clients and hardware changes are not excluded by this gate.

The answer is terminal, not an admission acknowledgement. That there is one means that an
outcome is available, **not** that every setting succeeded. `outcomes` has one item for each
supplied setting, with the setting and one of:

- `Applied`: BlueZ acknowledged the setter; not a guarantee against later changes.
- `Unknown`: the backend returned an error; it may have happened after dispatch.
  The item has the fault. Do not infer rollback or absence of effects.
- `NotAttempted`: an earlier setting failed, so this setter was never invoked.

The first error stops the sequence. There is no rollback or automatic replay.
If the state cannot be read afterwards, `after` is `None` and the outcomes are still there.
Transport loss or daemon restart leaves the caller's unobserved outcome unknown. Batches
are not durable jobs and are not replayed on restart. Inspect fresh settings
before explicitly retrying retained changes. Discarding a UI draft cancels no
already-submitted setter.

Local field drafts, Enter/Tab saves and Escape discard remain frontend-owned.
Do not assemble a patch from unsaved editor buffers, or silently resend uncertain
fields when another field is saved.

Hardware-free tests exercise whole-patch rejection, every failure position,
zero/max timeouts, snapshot failure, captured keys, independent adapters, the shared gate and
a caller that goes away: `src/daemon/tests/adapter.rs` and `tests/socket/adapters.rs`.
Live BlueZ/hardware acceptance remains separate.

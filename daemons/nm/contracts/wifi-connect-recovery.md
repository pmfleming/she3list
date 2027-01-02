# Owned Wi-Fi connection outcome recovery

The states of `wifi.connect` and the answers of `operation.status` to their owner share
a producer-native `revision`. It is a positive integer within one accepted request and
transport owner, not a producer epoch, collection watermark, sample sequence or
cross-stream ordering clock. A new connection/owner must forget the old cursor.

- Registration starts at revision 1, with the step `Accepted`.
- Each stored connect progress observation advances the revision. The state that is told
  is exactly that stored observation, including its revision.
- Terminal publication advances the revision, stores the state before delivery,
  and is immutable. Running/finished status reads atomically observe the task and
  retained outcome using the same lock order as publication and teardown.
- A known status is `Running { revision, last, .. }` or `Finished { revision, outcome }`.
  A connect that runs always has `last`, and `last` and `outcome` carry the same
  revision. An `outcome` is `Connected`, `Failed`, `Cancelled` or `Lost`, never progress.
  `Lost` is a connect whose NetworkManager went away or began anew: nobody cancelled it, and
  what became of it is not known. A cancellation, the time limit and the loss of
  NetworkManager each ask a connect to end, and the first of them that the daemon notices
  gives it its end.
- Cancellation-requested/timed-out flags are control observations, not completion
  evidence or new lifecycle events. The first says that a cancellation or the time limit
  was first, the second that it was the time limit; a lost NetworkManager sets neither.
  Cancellation intent is monotone. A read
  captured before Cancel cannot revoke it. Accepted task/admission lifetime still
  belongs to the worker until acknowledgement/unwind.
- Outcomes are owner-filtered, limited to 256 terminal records retained for five
  minutes, not durable. Foreign IDs, expired/evicted records and retired owners
  return `Unknown`, which has no private state or revision. Even if teardown still
  holds admission, retention loss cannot resurrect running or authorize a fresh
  cancellation against an already completed link.
- Terminal data is not retained indefinitely to support progress publication:
  progress/duplicate terminal publication after evidence expiry is suppressed.

The frontend accepts only positive revisions up to `2^53-1`: the type `Revision` has no
others, and a message with another number, or without one, cannot be read and is none. In
the same way there is no status or state of another shape, and none for another request or
stream than the one that was asked for. Duplicate/older observations are ignored. Accepted
work that was not confirmed stays unconfirmed and is not replayed. The request and its
connection supply identity across a reconnect: an operation belongs to the connection that
began it and is cancelled when that ends. A new connection that asks for the status of an old
request gets `Unknown`, and one that asks for its stream is refused with
`NoOperation::NotKnown`. Revisions alone never establish identity.
Revision exhaustion is not converted into success: the last revision is for a terminal
state, and a connect that would need it for progress is cancelled and has `Failed`.

One status read may be outstanding per active connection operation. The existing
15-second poll and 10-second reply deadline remain. Completed read failures allow
at most three automatic failures before explicit retry. A deadline does not cancel
or retire an outstanding transport read: polling stops, the owned read/admission
is retained, and a late owned answer may still converge. Terminal delivery or
transport owner loss retires local recovery. Manual Check status cannot overlap a
pending read; Cancel remains available and still requires terminal evidence.

Recovery reads never connect, answer/reopen a credential prompt, infer operation
success from link/connectivity state, or reconstruct missed health feedback. The
independent network collection chain and secret observers are unchanged.

Evidence: the tests of the runtime in `src/daemon_runtime.rs`, and those over a real
socket in `src/daemon/session_tests/`.
Other NM operation kinds do not gain retained terminal outcomes from this change.

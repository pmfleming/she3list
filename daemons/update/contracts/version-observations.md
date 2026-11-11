# Version and pin observations

`status --json` exposes optional `inputs` through the update-owned overview.
`shelllist-update-status::inputs` owns the bounded public record. Reads inspect
the configured `flake.lock` (v7, at most 1 MiB and 64 root inputs) and the existing
`delayed/queue.json` (at most 1 MiB); they never fetch, evaluate, approve, migrate,
acquire deployment locks or change updater eligibility.

Direct remote inputs retain reference, revision and source-revision timestamp.
Local worktrees and follows aliases are excluded from this independent-pin list.
Policy distinguishes explicit revisions, manually excluded inputs, the managed
input refreshed at candidate build, and the remaining delayed inputs. These are
configuration facts, not inferred user intent, newer-version comparisons, package
version constraints or evidence that a lock was deployed. A revision timestamp
is not its installation date.

Queue metadata retains first_seen and first_seen + delay_seconds. Matching uses
the same revision/base-lock comparison as the worker, including its treatment of
the managed input. Missing Git evidence leaves the match unknown. Queue read
failures remain separate from readable pins; no queue is not a completed update.
Baseline approval, power, build and transaction guards remain authoritative.

The session overview also retains each tool's associated generation package
versions from the existing inventory, joined by exact vendor_tool identity.
`fallbacks: null` means inventory unavailable; the managed profile's installed
version and source comparison are unchanged. Shelllist can therefore show vendor
0.1.8 as current and generation 0.0.33 simultaneously. This is not executable
resolution or a measurement of running processes.

Older workers may omit inputs; older inventory may lack vendor associations.
Consumers must not invent a pin, hold, fallback version or queue deadline from
missing fields. The existing read API version remains compatible.

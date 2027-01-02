# Version and pin observations

The overview carries `inputs`, or why nobody can say. `update_api::overview::Inputs` is
its bounded public record. Reads inspect the configured `flake.lock` (v7, at most 1 MiB and
64 root inputs); they never fetch, evaluate, approve, migrate,
acquire deployment locks or change updater eligibility.

Direct remote inputs retain reference, revision and source-revision timestamp.
Local worktrees and follows aliases are excluded from this independent-pin list.
Policy distinguishes explicit revisions, manually excluded inputs, the managed
input refreshed at candidate build, and the remaining delayed inputs. These are
configuration facts, not inferred user intent, newer-version comparisons, package
version constraints or evidence that a lock was deployed. A revision timestamp
is not its installation date.

Baseline approval, power, build and transaction guards remain authoritative.

The session overview also retains each tool's associated generation package versions
from the existing inventory, joined by exact vendor_tool identity.  Fallbacks that
are `None` mean that the inventory is unavailable; the managed profile's installed
version and source comparison are unchanged. Shelllist can therefore show vendor
0.1.8 as current and generation 0.0.33 simultaneously. This is not executable
resolution or a measurement of running processes.

An older inventory may lack vendor associations. Consumers must not invent a pin, hold or
fallback version from what is unknown.

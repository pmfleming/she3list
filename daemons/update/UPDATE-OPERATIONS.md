# Update operations

## Failed vendor builds

Build failures persist with the release/recipe/nixpkgs fingerprint (and Pi
extensions for Pi), error tail, derivation when available, and attempt timestamps.
Explicit builder failures without transport/resource symptoms are suppressed for
unchanged inputs. Unknown/transient failures back off from 30 minutes to one day.
Discovery continues; changed inputs are immediately eligible. Cancellation and
lock contention do not blacklist inputs. Other tools continue independently.

`sudo ai-tools retry TOOL` clears automatic suppression and tries again. It refuses
a rollback hold; use `resume` explicitly first. `check` preserves unresolved build
failure status. Stderr remains in the journal and its bounded tail is saved in
status. Old status records without failure metadata remain readable.

## Baseline diagnostics

`source preflight` includes a prediction for configuration eligibility. Dirty
sibling worktrees remain supported. Captured manifests include optional per-file
identities for path-specific refusal reasons; old v1 manifests still verify.
`source prepare` also returns `sourceManifest` for display-only deployed-source
comparisons. These records never authorize a deployment.

## Source-owner inspection

Privileged committed-source capture re-enters the installed worker once as the
configured source owner (`source archive ROOT DEST`). All Git object reads happen
inside that unprivileged process, rather than opening a PAM session per blob.
The parent validates and copies the export into a root-private directory and
checks source/lock hashes before using it. Other transaction-boundary inspections
remain separate so a long build never reuses stale verification. Git hardening,
symlink validation, cancellation and the shared deployment lock are unchanged.

Validation: workspace/all-target Rust suite, fingerprint/backoff unit test,
end-to-end suppression/recipe/retry/hold test, and clippy with warnings denied.

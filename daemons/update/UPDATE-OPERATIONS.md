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

Validation: workspace/all-target Rust suite, fingerprint/backoff unit test,
end-to-end suppression/recipe/retry/hold test, and clippy with warnings denied.

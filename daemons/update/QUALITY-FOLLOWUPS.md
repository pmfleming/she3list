# Five follow-up improvements

Baseline: `70695f6` (the preceding reviewed refactor, checkpointed separately).
Each numbered improvement is implemented and committed independently. Evidence
and logs are under `/tmp/update-worker-next-five/`.

## 1. Allocation-free unique GitHub asset selection

`src/vendor/discovery.rs` inspects at most two matching assets rather than
collecting a vector and indexing it. Missing and ambiguous assets retain the
same diagnostic. Discovery tests cover missing/duplicate archive and checksum
assets, as well as normal releases.

Validation: workspace/all-target tests, strict locked Clippy, formatting and
RQLens hotspots/clones. No dependency or public wire-format changes.

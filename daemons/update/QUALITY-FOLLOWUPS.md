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

## 2. Validate complete npm integrity digests

`src/vendor/discovery.rs` decodes SRI values into a bounded stack buffer and
requires 32 bytes for SHA-256 or 64 bytes for SHA-512. Both canonical padded and
unpadded encodings remain accepted; truncated digests, wrong digest lengths,
invalid trailing bits and excess padding are rejected. Full-length fixture
integrities replace the old one-byte placeholder; stored and fetched integrity
paths have regression coverage.

Validation: workspace/all-target tests, strict locked Clippy and formatting.
This deliberately tightens acceptance of malformed vendor metadata, not valid
release receipts. No dependencies were added.

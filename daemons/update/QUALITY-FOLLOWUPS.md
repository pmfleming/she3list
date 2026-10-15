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

## 3. Stream Python-v1 JSON through serde

`src/encoding.rs` uses a small serde formatter instead of recursively collecting
strings, joining arrays and sorting temporary object-entry vectors. The locked
serde_json configuration uses ordered BTreeMap keys; existing golden oracles
verify sorting, escaping, spacing and hashes. Integer-only identity inputs remain
mandatory, including nested values. Unicode fragments are escaped directly into
the output buffer without allocating a formatted string for each UTF-16 unit.

New frozen Python-generated oracles cover every ASCII character, DEL, Unicode
boundaries/surrogate pairs, empty containers, integer extremes and nested key
ordering. Python independently revalidated all five oracle cases. Formatting,
strict locked Clippy and all workspace/all-target tests pass. No external Python
interpreter is needed by the Rust tests.

## 4. Allocation-free stable version parsing

`src/vendor/model.rs` pattern-matches exactly three components and the end of the
iterator before parsing numeric fields. There is no temporary vector, indexed
access or scan through an arbitrary number of extra components. Existing ASCII
stable-version rules, leading-zero handling and numeric ordering are preserved.
Tests add empty/extra/signed/whitespace components, overflow in every position,
maximum-u64 ordering and leading-zero equivalence.

Validation: formatting, strict locked Clippy and workspace/all-target tests.

# Testing and Verification lens

Specifications live on the code, evidence lives in a ledger, and a gate checks
everything again. The design is in the she3list verification white paper; the
choices made where it is silent are in [DECISIONS.md](DECISIONS.md).

| Crate | What it is |
| --- | --- |
| `tv-contract` | The macros: `#[contract]`, `module_contract!` and `#[verifies]`. They check their fields and leave the item unchanged. |
| `tv-contract-syntax` | The grammar of those macros, shared with the scanner. |
| `tv-policy` | The rules: tiers, what each hash covers, staleness, what the gate accepts. Pure functions, no dependencies. |
| `tv-ledger` | The Turso database: schema, typed rows, SHA-256. |
| `tv` | The scanner, the check runner, the gate and the command line. |

## Writing a contract

```rust
use tv_contract::contract;

#[contract(
    id = "kit.focus.next",
    promise = "Moving focus forward never leaves the list.",
    statement = "∀ (len i : Nat), i < len → next len i < len",
    tier = T4,
)]
pub fn next(len: usize, i: usize) -> usize { /* … */ }
```

- `id` is stable: lowercase words separated by dots.
- `promise` is one plain sentence that ends with a full stop.
- `statement` is the formal statement. `statement_file = "specs/next.lean"`
  names a file below the crate's directory instead.
- `tier` is `T0` baseline, `T1` tested, `T2` model-tested, `T3`
  bounded-checked, `T4` proved or `D` design.

The attribute works on functions, methods and inline modules. Stable Rust allows
no attribute macro on `mod name;`, so a module in its own file states its
contract inside that file:

```rust
tv_contract::module_contract! { id = "kit.focus", promise = "…", statement = "…", tier = T1 }
```

A test names the specification it supports. `kind` and `category` are optional.

```rust
#[verifies("kit.focus.next", kind = conformance, category = invariant)]
#[test]
fn agrees_with_the_model() { /* … */ }
```

Kinds: `unit`, `integration`, `doc`, `property`, `simulation`, `ui`,
`conformance`, `differential`, `custom`. Only `conformance` and `differential`
support the claim "model-tested". Categories: `panic_freedom`, `invariant`,
`refinement`, `round_trip`, `conformance`, `specification_sanity`, `behaviour`.

## Commands

| Command | What it does | Writes to the ledger |
| --- | --- | --- |
| `tv scan [workspace]` | Finds every contract and records the specifications. Compiles nothing. | yes |
| `tv approve <id> --key <file> --as <name>` | Shows the current statement and signs its hash. | yes |
| `tv test` | Scans, runs `cargo test`, and records every test with a category. | yes |
| `tv status` | Each specification's tier and evidence, and what is stale or missing. | no |
| `tv explain <id>` | One specification: promise, statement, evidence, history. | no |
| `tv gate` | Checks everything again. Exit code 0 passes, 1 fails, 2 is an error. | no |

The usual order is `approve`, `test`, `gate`. The gate passes an item only if
the ledger holds a valid signature and a passing result for the current hashes
**and** a fresh run agrees. After any change to the code or the toolchain, run
`tv test` again; after a change to a statement, a person signs again.

`tv` needs `cargo` and `rustc` on the path, `ssh-keygen` for approvals, and an
up-to-date `Cargo.lock`.

### Places

| What | Flag | Variable | Default |
| --- | --- | --- | --- |
| Ledger | `--ledger` | `TV_LEDGER` | `$XDG_STATE_HOME/she3list-dev/ledger.db` |
| Allowed signers | `--allowed-signers` | `TV_ALLOWED_SIGNERS` | `$XDG_CONFIG_HOME/she3list-dev/allowed_signers` |
| Workspace | `--workspace` | | the current directory |

One ledger serves one workspace. Use another file for another project.

### Approvals

An approval is an SSH signature over the statement hash. To set it up:

1. Make a key that agents cannot use: one with a passphrase that is not loaded
   in an agent, or one on a security token.
   `ssh-keygen -t ed25519 -f ~/.ssh/tv_approval`
2. Put one line in the allowed-signers file: a name, then the public key.
   `owner ssh-ed25519 AAAA…`
3. In CI, supply the file from a place that agents cannot change.

`tv approve` warns if the key has no passphrase. A specification that was
approved and then deleted fails the gate until `tv approve --retire <id>` signs
its removal. To withdraw a person's approvals, remove their line.

A signature can be checked without `tv`:

```sh
echo "$hash" | ssh-keygen -Y verify -n she3list-tv-approval \
    -f allowed_signers -I owner -s signature
```

## What the hashes cover

Each hash is the SHA-256 digest of a text document that is stored in the ledger.

| Hash | Covers |
| --- | --- |
| Statement | Identifier, item path, tier, promise and formal statement |
| Code | The item and everything it may use: functions, types, impls, constants, macros and included files in the workspace; build scripts; and the version, checksum and features of every external package |
| Toolchain | The checker's name, the versions of its tools, and the settings that can change a result |

Comments and layout do not count. Documentation comments do, because macros can
read them.

## Checker commands

A checker implements the `Checker` trait in `crates/tv/src/checker.rs`. The one
for `cargo test` exists. **`LeanKernel` and `KaniBounded` are stubs that always
fail**, so nothing can pass at T3 or T4 yet.

This is the interface that the toolchain should offer, so that the stubs can be
filled by running a command. Nothing calls these commands yet.

```sh
lenses/tv/toolchain/bin/tv-lean-check --request request.json --out directory
lenses/tv/toolchain/bin/tv-kani-check --request request.json --out directory
```

Both must run from the current source, never from an earlier result.

`request.json`:

```json
{
  "version": 1,
  "workspace": "/absolute/path",
  "toolchain_hash": "64 hexadecimal digits",
  "items": [
    {
      "id": "kit.focus.next",
      "item": "kit_core::focus::next",
      "statement": "the text of the contract's statement",
      "statement_hash": "…",
      "code_hash": "…",
      "proof": "/absolute/path/of/the/proof.lean"
    }
  ]
}
```

`proof` is present only for Lean. It is the document that the ledger holds for
exactly these three hashes, and it is missing if there is none.

`directory/report.json`:

```json
{
  "version": 1,
  "checker_version": "lean 4.x, charon …, aeneas …",
  "results": [
    {
      "id": "kit.focus.next",
      "result": "passed",
      "detail": "one line, for people",
      "statement_hash": "copied from the request",
      "code_hash": "copied from the request",
      "toolchain_hash": "copied from the request",
      "axioms": ["propext", "Quot.sound"],
      "harnesses": [],
      "documents": ["kernel_transcript.txt"]
    }
  ],
  "documents": [
    { "file": "model.lean", "kind": "lean_model" },
    { "file": "kernel_transcript.txt", "kind": "kernel_transcript" },
    { "file": "axioms.txt", "kind": "axiom_list" }
  ]
}
```

Rules:

- `result` is `passed` or `failed`. An item that could not be checked (a
  timeout, an unsupported construct, no proof) is `failed`, and `detail` says why.
- The exit code is 0 if a report was written, whatever the results are. Any other
  exit code means that nothing was checked, and fails the gate.
- An item without a result, or with two, fails the gate.
- Document kinds are `lean_model`, `kernel_transcript`, `axiom_list` and
  `bounded_report`. File names are relative to the output directory.
- **Lean:** the theorem that is checked must state exactly the `statement` in the
  request, about the freshly extracted item. `axioms` lists what the kernel
  reports for that theorem. The gate rejects any axiom other than `propext`,
  `Classical.choice` and `Quot.sound`.
- **Kani:** each entry of `harnesses` is
  `{ "name": "…", "bound": "…", "covers_satisfied": 2, "covers_total": 2 }`.
  An item passes only with at least one harness, at least one cover property,
  and every cover property satisfied.

Each command also takes `--toolchain` and prints one `key: value` line for every
tool version and setting that could change a result. `tv` makes the toolchain
document from those lines, with `tv_policy::documents::toolchain`.

## Building and testing

There is no Rust toolchain on the path; Nix provides the pinned one.

```sh
nix develop /path/to/daemon-framework -c cargo test --workspace
```

The tests need `ssh-keygen`. They build small workspaces in temporary
directories and share one build directory below `target/tmp`.

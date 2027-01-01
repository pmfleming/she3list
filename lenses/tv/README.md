# Testing and Verification lens

Specifications live on the code, evidence lives in a ledger, and a gate checks
everything again. The design is in the she3list verification white paper; the
choices made where it is silent are in [DECISIONS.md](DECISIONS.md).

| Crate | What it is |
| --- | --- |
| `tv-contract` | The macros: `#[contract]`, `module_contract!` and `#[verifies]`, which check their fields and leave the item unchanged, and `require_overflow_checks!`. |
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
  bounded-checked, `T4` proved or `D` design. An item needs the evidence of the
  tier it claims and of no other.
- `definitions = "specs/focus.lean"`, optional, names a Lean file with definitions
  that the statement uses. It is signed together with the statement.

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

### Proved in Lean (T4)

The statement is one Lean proposition about the function as Charon and Aeneas
translate it. `f x = .ok r` means "`f x` returns `r` without panicking".

```rust
#[contract(
    id = "undo.newest_first",
    promise = "Undo returns the newest revision and removes only that one.",
    statement = r#"
        ∀ (stack : alloc.vec.Vec Std.U32) (current : Std.U32),
          ∃ rest, step_back stack current = .ok (newest_or stack current, rest) ∧
            rest.val = without_newest stack
    "#,
    definitions = "specs/undo.lean",
    tier = T4,
)]
```

`tv prove` writes the theorem `contract_undo_newest_first` without a proof into
`UndoSample/Spec.lean` in `proofs/` at the root of the repository. Write the same
theorem with a proof into `UndoSample/Proof.lean`, and run `tv prove` again. The proof
imports the model and the definitions, never `Spec`.

A proof holds only for builds with overflow checks, and Cargo takes that setting from
the root of the workspace, wherever the crate is used. Put
`tv_contract::require_overflow_checks!();` into the root of a proved crate: it does
not compile without them.

A contract without a theorem fails alone; the others are still checked.

A crate with a part that cannot be translated can keep that part behind a default
feature, and be proved without it:

```toml
[package.metadata.tv]
prove-without-default-features = true
```

A library function that Aeneas does not know comes out as an axiom, and no proof
may rest on it. A hand-written model can take its place:
`verification/models/alloc.vec.Vec.pop.lean` in the workspace defines
`alloc.vec.Vec.pop`. A model is trusted, not proved. It counts only while
`tv approve alloc.vec.Vec.pop --model` has signed its current text, and
`tv status` names it under every proof that rests on it. See `examples/undo-sample`.

### Bounded-checked with Kani (T3)

A harness in the same package names the contract. It says what is checked, so its
text is signed with the statement. Every harness needs a `cover!` that is reached.
See `examples/frame-codec`.

```rust
#[cfg(kani)]
#[verifies("frame.round_trip")]
#[kani::proof]
fn round_trip() { /* … */ }
```

## Commands

| Command | What it does | Writes to the ledger |
| --- | --- | --- |
| `tv scan [workspace]` | Finds every contract and records the specifications. Compiles nothing. | yes |
| `tv approve <id> --key <file> --as <name>` | Shows the current statement, with the definitions or harnesses behind it, and signs its hash. With `--model`: a hand-written model. With `--retire`: the removal of a contract. | yes |
| `tv test` | Scans, runs `cargo test`, and records every test with a category. | yes |
| `tv prove [id…]` | Checks T4 items with Lean and T3 items with Kani, and records the results with every document. | yes |
| `tv status` | Each specification's tier and evidence, and what is stale or missing. A proof that only lacks the signature reads "proved by the kernel, awaiting the owner's approval"; the gate still refuses it. | no |
| `tv explain <id>` | One specification: promise, statement, evidence, history. | no |
| `tv gate` | Checks everything again. Exit code 0 passes, 1 fails, 2 is an error. | no |
| `tv cards [--unreviewed]` | Every proof, harness and test with its category and review, and for a proof what the ledger supports. | no |
| `tv card <subject>` | One review card. `--explain <text> --by <name>` and `--category <name>` fill it in. | if filled in |
| `tv review <subject> --as <name>` | Records that a person read the card. `--flag` says that something is wrong. | yes |
| `tv approvals export <dir>`, `import <dir>` | Signed approvals and retirements as text files, for Git. | import |
| `tv document <hash>` | Prints a document from the ledger. `tv explain` lists the hashes. | no |
| `tv request lean\|kani <dir>` | Writes what a checker needs, and checks nothing. | no |

The usual order is `approve`, then `test` and `prove`, then `gate`. The gate passes an item only if
the ledger holds a valid signature and a passing result for the current hashes
**and** a fresh run agrees. After any change to the code or the toolchain, run
`tv test` or `tv prove` again; after a change to a statement, a person signs again.

`tv` needs `cargo` and `rustc` on the path, `ssh-keygen` for approvals, an
up-to-date `Cargo.lock`, and `nix` for T3 and T4. The first proof on a machine
builds the pinned tools, which takes about half an hour.

### Places

| What | Flag | Variable | Default |
| --- | --- | --- | --- |
| Ledger | `--ledger` | `TV_LEDGER` | `$XDG_STATE_HOME/she3list-dev/ledger.db` |
| Allowed signers | `--allowed-signers` | `TV_ALLOWED_SIGNERS` | `$XDG_CONFIG_HOME/she3list-dev/allowed_signers` |
| Proof tools | `--toolchain` | `TV_TOOLCHAIN` | `lenses/tv/toolchain` below a folder above the workspace |
| Proofs | `tv prove --proofs` | `TV_PROOFS` | `proofs`, with a `lakefile.toml`, in the workspace, or above it in the same repository |
| Workspace | `--workspace` | | the current directory |

One ledger serves one workspace. Use another file for another project.

In a checkout of this repository nothing has to be set for the proofs: `tv` takes the
ones of that checkout, so every branch and every worktree is checked against its own.
`tv prove` writes the generated files there, and only `Proof.lean` is written by hand.
Its first line says which folder it uses and why: found in this repository, named by
`TV_PROOFS` or named by `--proofs`. It never looks above the folder with `.git`.

### Approvals

An approval is an SSH signature over the statement hash. Only the owner gives one; see
"What the owner decided" below. To set it up:

1. Make a key with a passphrase. One that agents cannot use at all, on a security
   token or with a passphrase that is stored nowhere, protects more.
   `ssh-keygen -t ed25519 -f ~/.ssh/tv_approval`
2. Put one line in the allowed-signers file: a name, then the public key.
   `owner ssh-ed25519 AAAA…`
3. In CI, supply the file from a place that agents cannot change.

`tv approve` warns if the key has no passphrase. A specification that was
approved and then deleted fails the gate until `tv approve --retire <id>` signs
its removal. To withdraw a person's approvals, remove their line.

Only a valid signature of somebody in that file retires a contract, so list nobody
but the owner.

`tv approvals export <dir>` writes each valid approval and retirement as one text
file: what was signed, its hash, and the signature. The files are stable and can be
committed: their place in this repository is [`proofs/approvals`](../../proofs/approvals/README.md).
`tv approvals import <dir>` verifies every signature against the
allowed-signers file, which stays outside the repository, and reads all files or
none. On a fresh ledger, run `tv prove` and `tv test` after the import, then the gate.

A signature can be checked without `tv`:

```sh
echo "$hash" | ssh-keygen -Y verify -n she3list-tv-approval \
    -f allowed_signers -I owner -s signature
```

### In CI

There is no CI yet. This is how a run gets what it needs:

1. **Code, proofs and approvals** come with one checkout of the repository. Nothing
   else is fetched, and the three always belong together.
2. **The allowed-signers file** comes from a protected setting of the CI system, not
   from the checkout, because whoever can change the repository could add a key to it.
   `TV_ALLOWED_SIGNERS` names it.
3. **The ledger** starts empty. `TV_LEDGER` names a file outside the checkout.
4. **The proof tools** come from the flake in `toolchain`, through a binary cache that
   the project controls: building them takes half an hour, and nobody else keeps the
   compiled Mathlib modules for certain.

```sh
tv approvals import proofs/approvals    # refuses all if one signature is not valid
tv prove
tv test
tv gate
git diff --exit-code -- proofs          # the generated files are the ones committed
```

The import fails while `proofs/approvals` holds no approval, and so does the gate then.
A change that deletes a file there needs the same look as one that deletes a contract.

### What the owner decided (31 December 2026)

- **The proofs are in this repository,** in the folder `proofs`, and the exported
  approvals are kept there too. CI will read both from the repository and build its own
  ledger.
- **Only the owner approves or retires.** No tool and no agent runs `tv approve`, with
  or without `--retire` or `--model`, and none makes a signing key.
- **For now the signing key is unlocked by the desktop keyring as it is.** The key is not
  made yet. It will be one SSH key whose passphrase is an item in the owner's login
  keyring. The keyring is open while the owner is logged in, so this does not stop a
  program running as the owner from signing: the rule above is a rule, not a lock. Step
  1 above describes the stronger arrangement, which follows if the project matures. `tv approve` should say
  this plainly where it warns today about a key without a passphrase.
- **A higher tier needs no lower one.** An item proved in Lean needs no bounded check
  and no test beside it.
- **After an update of the proof tools a new proof is enough.** The statements are not
  signed again.

## What the hashes cover

Each hash is the SHA-256 digest of a text document that is stored in the ledger.

| Hash | Covers |
| --- | --- |
| Statement | Identifier, item path, tier, promise and formal statement; the definitions file or the Kani harnesses that give it its meaning |
| Code | The item, every function its statement names, and everything they may use: functions, types, impls, constants, macros and included files in the workspace; build scripts; and the version, checksum and features of every external package |
| Toolchain | The checker's name, the versions of its tools, and the settings that can change a result. For Lean and Kani: the flake's lock file and the checker's own store path; for Lean also every hand-written model |

Comments and layout do not count. Documentation comments do, because macros can
read them.

## Checkers

A checker implements the `Checker` trait in `crates/tv/src/checker.rs`. There are
three: `cargo test`, `lean-check` and `kani-check`. The last two are built from the
flake in [toolchain](toolchain/REPORT.md) and run as programs:

1. `tv` writes a request: a copy of the source, the statements as Lean theorems, the
   definitions and models, and `request.json` with the hash of each file. It scans
   the copy again and compares.
2. The checker verifies those hashes, checks, and writes `result.json` and its
   documents.
3. `tv` accepts the answer only if the exit code and the report agree, and the report
   names the same request, source, statement, proof and tools.

| Exit code | Meaning | In the ledger | At the gate |
| --- | --- | --- | --- |
| 0 | Proved, or verified within its bound | passed | passes |
| 1 | Refused | failed | fails: "it failed" |
| 2 | The code or statement cannot be translated | unsupported | fails: "it was not checked" |
| 3, or anything else | A tool is broken | nothing | fails: "tool broken, no verdict" |

A broken tool leaves its output in a temporary folder, and the message names it.

## Building and testing

There is no Rust toolchain on the path; the development shell of the repository has it.

```sh
nix develop -c cargo test -p tv -p tv-contract -p tv-contract-syntax -p tv-ledger -p tv-policy
```

The tests need `ssh-keygen`. They build small workspaces in temporary directories.

The tests of the whole path, from an approval through the real proof tools to the
gate, and one must-fail case for each thing that can go wrong, take several minutes.
They run only when asked for:

```sh
nix develop -c \
    cargo test -p tv --test suite proofs -- --ignored --nocapture --test-threads 4
```

`toolchain/check.sh selftest` tests the two checkers alone, with seeded bugs and
dishonest proofs.

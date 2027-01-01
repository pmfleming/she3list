# Proofs

Lean proofs about the Rust code of this repository, and the owner's signatures. The
contracts stand on the code itself, as `#[contract]`; see
[`lenses/tv/README.md`](../lenses/tv/README.md).

On 1 January 2027 every contract of `kit-core` (55) and of `store-logic` (43) is proved.
`tv status` says what holds now.

Each verified crate has one folder:

| File | Written by | Purpose |
|---|---|---|
| `Model.lean` | Charon and Aeneas | The Rust code as Lean definitions. Never edited. |
| `Spec.lean` | `tv prove` | The contracts from the Rust source, as theorems without proofs. Never edited. |
| `Definitions/`, `Models/` | `tv prove` | Hand-written definitions and library models, copied from the crate. Never edited here. |
| `Proof.lean` | A person or an agent | The same theorems, proved. Imports `Model` and `Definitions`, never `Spec`. |

`tv prove` overwrites everything but `Proof.lean`, and no check reads the other
files back, so editing them changes nothing. Commit them with the code they were made
from.

After a merge that changes `store/logic` or `ui/kit-core`, run `tv prove` and commit what
it writes here, also when a contract then shows as not proved.

[`approvals/`](approvals/README.md) holds the approvals that the owner has signed.

## Check a crate

At the root of the repository, for all crates or for some contracts:

```
tv prove
tv prove kit.focus.one
```

It finds this folder by itself; `TV_PROOFS` or `--proofs` names another. Exit code 0
means that every contract is proved. The results and every document go into the ledger.
The samples `focus-sample` and `undo-sample` are workspaces of their own: run it in
their folders in `lenses/tv/examples`.

## Work on a proof

Run `tv prove` once; without a `Proof.lean` it writes the other files and stops.
Then, in this folder:

```
nix develop ../lenses/tv/toolchain           # Lean, and AENEAS_LEAN
mkdir -p .lake && cp "$AENEAS_LEAN/package-overrides.json" .lake/
lake build KitCore
```

The overrides file points Lake at the compiled Aeneas library in the Nix store,
so nothing is downloaded. `Spec.lean` warns about `sorry`: that is its job.

A new crate needs a `lean_lib` entry in `lakefile.toml`.

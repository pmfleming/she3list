# she3list proofs

Lean proofs about she3list's Rust code. The code and the contracts are in the
she3list repository; only proofs live here.

Each verified crate has one folder:

| File | Written by | Purpose |
|---|---|---|
| `Model.lean` | Charon and Aeneas | The Rust code as Lean definitions. Never edited. |
| `Spec.lean` | `tv prove` | The contracts from the Rust source, as theorems without proofs. Never edited. |
| `Definitions/`, `Models/` | `tv prove` | Hand-written definitions and library models, copied from the project repository. Never edited here. |
| `Proof.lean` | A person or an agent | The same theorems, proved. Imports `Model` and `Definitions`, never `Spec`. |

`tv prove` overwrites everything but `Proof.lean`, and no check reads the other
files back, so editing them changes nothing.

## Check a crate

In the crate's folder in the she3list repository:

```
tv prove
```

It finds this repository beside a folder above the crate, or takes it from
`--proofs`. Exit code 0 means that every contract is proved. The results and every
document go into the ledger.

## Work on a proof

Run `tv prove` once; without a `Proof.lean` it writes the other files and stops.
Then:

```
nix develop <she3list>/lenses/tv/toolchain   # Lean, and AENEAS_LEAN
mkdir -p .lake && cp "$AENEAS_LEAN/package-overrides.json" .lake/
lake build
```

The overrides file points Lake at the compiled Aeneas library in the Nix store,
so nothing is downloaded. `Spec.lean` warns about `sorry`: that is its job.

A new crate needs a `lean_lib` entry in `lakefile.toml`.

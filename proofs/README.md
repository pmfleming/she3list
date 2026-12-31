# she3list proofs

Lean proofs about she3list's Rust code. The code and the contracts are in the
she3list repository; only proofs live here.

Each verified crate has one folder:

| File | Written by | Purpose |
|---|---|---|
| `Model.lean` | Charon and Aeneas | The Rust code as Lean definitions. Never edited. |
| `Spec.lean` | `lean-check` | The contracts from the Rust doc comments, as unproved theorems. Never edited. |
| `Proof.lean` | A person or an agent | The same theorems, proved. Imports `Model`, never `Spec`. |

`lean-check` overwrites the first two on every run, so editing them changes
nothing.

## Check a crate

From `lenses/tv/toolchain` in the she3list repository:

```
nix run .#lean-check -- ../examples/focus-sample --proofs <this repository> --out <empty folder>
```

Exit code 0 means every contract is proved. The toolchain's `REPORT.md` explains
the other codes and the documents written to the output folder.

## Work on a proof

```
nix develop <she3list>/lenses/tv/toolchain   # Lean, and AENEAS_LEAN
mkdir -p .lake && cp "$AENEAS_LEAN/package-overrides.json" .lake/
lake build
```

The overrides file points Lake at the compiled Aeneas library in the Nix store,
so nothing is downloaded. `Spec.lean` warns about `sorry`: that is its job.

A new crate needs a `lean_lib` entry in `lakefile.toml`.

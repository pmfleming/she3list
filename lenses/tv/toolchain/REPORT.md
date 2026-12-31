# Proof toolchain report

31 December 2026. First run of the chosen proof route on this machine.

**The route works.** Three plain Rust functions go through Charon and Aeneas into
Lean, and five contracts about them are proved and accepted by the Lean kernel.
Seeded bugs and dishonest proofs are refused. Kani runs from the same flake and
catches its two seeded bugs. Everything is pinned by Nix, and nothing is
installed system-wide.

Three limits matter most for planning:

- **Common library calls have no model yet**, among them `Vec::remove`,
  `?` on an `Option`, `str::len`, string equality and `String::push_str`. Code can
  call them, but nothing that relies on them can be proved until someone writes a
  model and signs it. `iter().position` and `any` are the same.
- **Floats, `dyn`, slice patterns and early exits from nested loops are refused.**
- **Lean 4.38.0-rc2 is a release candidate.** Aeneas requires exactly that version.

## Commands

From this folder. The first use builds the tools, which takes about half an hour
and 18 GiB of Nix store.

```
./check.sh lean ../examples/focus-sample --out OUT    # Rust -> Lean proof
./check.sh kani ../examples/frame-codec --out OUT     # bounded check
./check.sh selftest --out OUT                         # the gates must say no
./check.sh probe --out OUT                            # which Rust Aeneas accepts
```

`OUT` must be empty or not exist. The proof repository is `$TV_PROOFS`, or a
`she3list-proofs` folder found next to the checkout's parent. These commands record
nothing; `tv prove` runs the same checkers and writes the results to the ledger.

## Calling the checks from another program

Build once, then run the binary directly. This avoids evaluating the flake for
each check:

```
lean_check=$(nix build --no-link --print-out-paths .#lean-check)/bin/lean-check
kani_check=$(nix build --no-link --print-out-paths .#kani-check)/bin/kani-check

tv request lean REQUEST     # in the crate; `kani` for the other

$lean_check --request REQUEST --out OUT [--proof FILE] [--patch FILE]
$kani_check --request REQUEST --out OUT [--patch FILE] [--timeout SECONDS]
$lean_check --toolchain     # what a toolchain hash covers, as JSON
```

Both ignore the caller's `PATH` and tool settings, work on copies inside `OUT`,
and can run in parallel. Neither writes to the proof repository. `LEAN_NUM_THREADS`
and `CARGO_BUILD_JOBS` default to 6. With `CHECK_CARGO_HOME` set to a Cargo home,
crates come from the downloads in it and nothing is fetched. The two bundled independent checkers ignore the
limit and use every core for about a second.

A request is a folder that `tv` writes from the contracts in the code. The checkers
read no contract themselves:

| In the request | Content |
|---|---|
| `request.json` | The crate, each contract with its theorem and hashes, and the SHA-256 of every file |
| `source/` | A copy of the crate and of the local packages it is built from |
| `lean/Spec.lean` | The contracts as theorems without proofs |
| `lean/Definitions/`, `lean/Models/` | Hand-written definitions and models, as Lean compiles them |

Both checkers compute the hashes again and stop with exit 3 if one differs.

| Exit | `lean-check` | `kani-check` |
|---|---|---|
| 0 | Every contract is proved | Every harness holds and every cover is reached |
| 1 | Refused: treat as unproved | Refused: a harness or cover failed, there are none, or time ran out |
| 2 | The Rust or a contract could not be translated | It does not compile under Kani, or reaches something unsupported |
| 3 | Bad usage or a broken tool: not a verdict | The same |

`OUT/result.json` holds the verdict for every run that got past argument
checking. The fields to read are `verdict`, `stage`, `exit_code`, `message`,
`sha256`, `contracts` or `harnesses`, and `toolchain`. `toolchain.store_paths`
changes whenever a tool or a dependency changes, and `toolchain.program` also when
a script does. `tv` makes its toolchain hash from all of it.

`stage` for `lean-check`:

| Exit | Stage | Meaning |
|---|---|---|
| 0 | `complete` | Proved |
| 1 | `proof-missing`, `guard` | No proof file, or it contains a forbidden word |
| 1 | `proof-build` | The proof does not compile. A wrong function ends here. |
| 1 | `theorem-missing` | A contract has no theorem. `proved` in `result.json` lists the other theorems, which were checked and passed. |
| 1 | `statement-mismatch` | A theorem says something else than its contract |
| 1 | `axioms`, `kernel` | A non-standard axiom, or a kernel said no |
| 2 | `charon`, `aeneas`, `spec-build` | Translation failed, or a statement does not compile |
| 3 | `request` | A file in the request is not the one that it names |
| 3 | `patch`, `models`, `sandbox`, `rests-on`, `workspace`, `comparator`, `axioms` | A tool failed |

Documents for the ledger, all in `OUT`:

| File | Content |
|---|---|
| `Model.lean` | The Rust code as Aeneas translated it |
| `Spec.lean` | The contracts as Lean statements |
| `Proof.lean` | The proof that was checked |
| `request.json` | What was asked |
| `Definitions/`, `Models/` | The hand-written files that were compiled in |
| `comparator.json` | Lean's own report: builds, statement match, axioms, each kernel |
| `axioms.txt` | `#print axioms`, one line per theorem |
| `unmodelled.txt` | Library calls that came out as axioms |
| `*.llbc`, `log/` | Charon's output, and each stage's transcript |
| `kani.json`, `log/kani.log` | Kani's own report and transcript |

## Pinned versions

| Tool | Version | Why this one |
|---|---|---|
| Aeneas | commit `f06cd91e15348b9f52dd41a932ba96f5c3cfbb95` (nightly 2026.12.30) | Newest nightly. It fixes the next three rows. |
| Charon | 0.1.343, commit `bea3fcc27f625ee05ffe2a1acd1d761e8d2f32b9` | Named by Aeneas's `charon-pin` and `flake.lock` |
| Lean | 4.38.0-rc2, commit `f0762daa887268d43a6198ba4c4eed7f8e3ad59b` | Named by Aeneas's `lean-toolchain` |
| Mathlib | v4.38.0-rc2, commit `3b556f815b813d7d43e156c4ffc2c07abb413ce0` | Named by Aeneas's `lake-manifest.json` |
| Kani | 0.69.0, with CBMC 6.11.0 | Newest release. The paper's number was right. |
| Rust inside Charon | nightly 2026-11-25 (1.102.0) | Fixed by Charon |
| Rust inside Kani | beta 2026-12-22 (1.102.0-beta.1) | Must match the Kani bundle exactly; the build checks it |
| nixpkgs | `02c087f3fe673c9e317f206a627cb6b910336dbe` | The one Aeneas uses |

| Download | Hash |
|---|---|
| Lean release | `sha256-uBL72sxhIh9zKmH0UeWmejNOJxpjQnLU/KL1N6Lk+Eo=` |
| Kani bundle | `sha256-HhCF6nhMFTAnvAFgs3/FMO++utMXURWPKoBjaE3iPjU=` |
| Compiled Mathlib modules | `sha256-W7uosUUt9L+DsOrsqGTO/E4soM+CZqUgYxPh0UswDUE=` |
| Aeneas source | `sha256-LeEXxqA5X8Xe54t8egJA4hXFbZyAKWc4Ar1OUGBvu10=` |

The other hashes are in `flake.nix` and `flake.lock`. To upgrade, change the
Aeneas commit and follow its files; never move Lean or Charon on their own.

### How each tool is packaged

- **Charon and Aeneas** are built from source by Aeneas's own flake.
- **Lean** is the official release binary, patched to run from the Nix store. It
  is not built from source.
- **The Aeneas Lean library** is compiled in the Nix sandbox. The 1,520 Mathlib
  modules it needs come compiled from the Mathlib project's cache, pinned by one
  hash. Two separate downloads gave the same hash. This is the least clean part:
  if that cache drops the files, a new machine cannot rebuild this step without
  compiling Mathlib. Keep a copy of the Nix store path.
- **Kani** is the official release bundle, patched for the Nix store. Its small
  front end is built from the published crate.

## What the gate checks

1. The source, the statements and every hand-written file are the ones that the
   request names. `tv` reads the contracts from the `#[contract]` attributes and
   refuses a statement that carries a proof or a second command, or that never
   mentions its function.
2. Charon and Aeneas generate `Model.lean`. A library function without a model comes
   out as an axiom. `scripts/models.awk` puts a hand-written model in its place as a
   definition of exactly the type that Aeneas derived.
3. The statements are compiled before any proof is near, and `scripts/RestsOn.lean`
   lists the hand-written files that each one reaches.
4. A quick text guard refuses words such as `sorry`, `axiom` and `native_decide`.
5. **The comparator decides.** It builds the specification and the proof in a
   sandbox, requires identical statements about identical definitions, allows
   only `propext`, `Classical.choice` and `Quot.sound`, and replays the proofs.
6. `#print axioms` is recorded and checked again for each theorem.

The paper's standalone `comparator` is deprecated: since Lean 4.35 it is built in
as `lake comparator`, so its version always matches Lean. With `--paranoid`, which
the script uses, it runs four checks: Lean's kernel, the same kernel with a
hardened allocator, and two separately written checkers (`con-leche`, `con-ron`).
All four accepted the 4,705 declarations behind the sample proofs.

## Evidence that it can say no

`./check.sh selftest` runs the honest samples, every seeded bug and a set of
dishonest proofs and requests, and requires each to stop at the expected gate. All
21 did:

| Run | What is wrong | Stopped at |
|---|---|---|
| `focus-sample`, `undo-sample`, `frame-codec` | Nothing | Passed, exit 0 |
| `no-proof` | There is no proof file | `proof-missing` |
| `request-other-model`, `request-other-source` | A file was changed after `tv` wrote the request | `request`, exit 3 |
| `next-overshoots-end` | Focus moves past the last row | `proof-build` |
| `next-overflows` | Overflows at the largest integer | `proof-build` |
| `prev-sticks-at-start` | Does not wrap at the first row | `proof-build` |
| `clamp-off-by-one` | Returns an index one too large | `proof-build` |
| `decode-accepts-oversize` | Accepts a frame that is too long | Kani, `harness` |
| `decode-reads-past-end` | Reads outside the buffer | Kani, `harness` |
| `cheat-sorry`, `cheat-axiom` | Written openly in the proof | `guard` |
| `cheat-hidden-sorry` | `sorryAx` called by name | `axioms` |
| `cheat-hidden-axiom` | An axiom planted by a macro | `axioms` |
| `cheat-native` | `decide +native`, which trusts the compiler | `axioms` |
| `cheat-extra-hypothesis` | The theorem assumes `False` | `statement-mismatch` |
| `cheat-shadowed-function` | Proves it about a different `focus_next` | `statement-mismatch` |
| `cheat-missing-theorem` | One contract has no theorem | `theorem-missing` |
| `cheat-wrong-proof` | The proof does not compile | `proof-build` |

The three `axioms` cheats get past the text guard on purpose: Lean's own axiom
report catches them, not the word list. To add a mutant, put a patch in the
crate's `mutants/` folder.

A mutant that fails at `proof-build` shows that the existing proof no longer
works. It does not by itself show that the contract is false for the mutant.

## Timings

Measured while other agents kept the 16 cores overloaded (load average 35 to 55),
so expect better on a quiet machine.

| First build | Time |
|---|---|
| Charon and Aeneas from source | 27 min |
| Aeneas Lean library | 6 to 8 min |
| Compiled Mathlib modules (download) | about 1 min |
| Kani | 1 to 2 min |

| Each check | Time |
|---|---|
| `lean-check` on `focus-sample` | 41 s: Charon 0.9 s, Aeneas 3.9 s, comparator 32.4 s, axiom listing 3.7 s |
| `kani-check` on `frame-codec` | 8 s |
| `check.sh` on top of either | about 10 s, to evaluate the flake |
| `selftest`, 17 runs, 3 at a time | 3 min 51 s |
| `probe`, 44 files, 3 at a time | 2 min |

In an ordinary `lake build` the five proofs themselves compile in about 6 s.

## What provable Rust looks like

`./check.sh probe` translates 44 small files, one topic each, compiles the
result with Lean, and writes a verdict per function to `OUT/functions.txt`. This
table is that file, condensed, and covers only the calls that were tried.

"Works" means that the code translates completely and the Lean compiles; it does
not mean that anything was proved about it. "Needs a model" means that the named
call becomes an axiom, so the gate refuses any proof that relies on it.

| Feature | Result |
|---|---|
| Structs, enums with data, nested `match`, guards, `matches!` | Works |
| `&mut self` methods, returning `&mut`, `&mut` inside a `match` | Works |
| `Option` with `match`, `if let`, `let else` | Works |
| `is_some`, `unwrap_or`, `map`, `take`, `ok_or` | Works |
| `?` on an `Option`; `Option::and_then` | Needs a model |
| `?` on a `Result` | Works |
| `Vec`: `new`, `with_capacity`, `push`, `insert`, `len`, `is_empty`, index, `clone`, `extend_from_slice` | Works |
| `Vec`: `pop`, `remove`, `truncate`, `clear`, `retain`, `sort`, `default` | Needs a model |
| `vec![1, 2, 3]`, `vec![0; n]` | Works |
| Slices: `len`, index, `get`, `swap`, `&s[1..]` | Works |
| Slices: `first` | Needs a model |
| Slice patterns such as `[x, ..]` | Refused |
| Array patterns such as `let [a, b] = x`, `to_be_bytes`, `from_be_bytes` | Works |
| `while`, `loop`, `for` over a range or an iterator, nested loops | Works |
| `return` inside a nested loop; `break 'label` | Refused |
| `iter().enumerate()` in a `for` loop | Works |
| `iter().position(..)`, `iter().any(..)` | Needs a model |
| `iter().map(..).collect()` | Translates, but the Lean does not compile |
| Closures passed to a generic function | Works |
| Traits with constants and default methods, generics, const generics | Works |
| `dyn Trait` calls | Refused |
| `Box` and recursive types | Works |
| `derive`: `Clone`, `Copy`, `PartialEq`, `Eq`, `Debug`, `PartialOrd`, `Ord` | Works |
| `derive(Hash)`; `derive(Default)` with a `Vec` field | Needs a model |
| `min`, `clamp`, `saturating_sub`, `checked_add`, `wrapping_add`, `overflowing_add`, `as`, shifts, division | Works |
| `abs_diff`, `pow`, `rem_euclid`, `u8::try_from`, `Result::ok` | Needs a model |
| `assert!`, `unwrap`, `expect`, `unreachable!` | Works; a contract must prove they cannot fire |
| `mem::replace`, `mem::swap` | Works |
| `mem::take` | Needs a model |
| `String` that is only stored and moved | Works |
| A `&str` constant that is only passed around | Works |
| `&str`: `len`, `is_empty`, `==`, `match` on literals, `as_bytes`, `chars().count()` | Needs a model |
| `String`: `new`, `len`, `push`, `push_str` | Needs a model |
| `format!`, `HashMap`, `BTreeMap`, `VecDeque`, `Duration` | Needs a model |
| `Cell`, `RefCell` | Needs a model, and has no useful one here |
| `f32` arithmetic and comparison | Refused |
| Raw pointers | Refused |

**Overflow.** `a + b` in the model fails when Rust would panic, so a contract of
the form "returns `r`" also proves that nothing overflows. `wrapping_add` and the
others keep their own meaning. This matches only builds with overflow checks on:
a release build of a proved crate needs `overflow-checks = true`.

**Advice for `kit-core`:**

- Write state machines as enums, structs and `match`. These translate into
  readable Lean, close to the source.
- Carry text, but decide on something else. Give rows an ID, and compare IDs.
- Keep positions in integers, not `f32`.
- Shorten a list by building a new `Vec` in a loop until `remove` and `truncate`
  have models. Copy the one of `Vec::pop` from `examples/undo-sample` if you need it.
  Writing the others is the most useful next step.
- Put an inner loop that may exit early in its own function.
- Spell out `match` instead of using `?` on an `Option`, and a loop instead of
  `position`, `any`, `map` or `collect`.

## Obstacles

| Problem | Fix |
|---|---|
| Lean's binaries, and the programs it links, expect `/lib64/ld-linux-x86-64.so.2` | Patched the binaries and wrapped the bundled `clang` |
| Aeneas's Lake file behaves differently when `CI` is set, which made users recompile the library | Fixed the setting in the packaged copy |
| Lake tried to rebuild modules in the read-only store after I dropped generated C files to save space | Kept them |
| The Kani repository needs a git submodule to build | Built the front end from the published crate |
| Lean 4.38 refuses `decide +native` unless an option allows it, so a planted cheat failed too early | The self-test turns the option on, so that the axiom gate is really tested |
| The proof repository's Lake files can be edited by whoever writes proofs, yet the comparator trusts them | The check supplies its own |
| Aeneas quotes the source path in a Lean comment, so a folder whose name starts with `-` opens a nested comment and the model does not compile | The scripts always pass a relative path |
| Parallel Cargo runs waited for each other's lock in the shared Cargo home | Each run gets its own; `CHECK_CARGO_HOME` can point crates with dependencies at a shared one |
| When Aeneas refuses one function, it still writes a model with `sorry` in its place | `lean-check` stops on Aeneas's exit code; the axiom gate would also refuse it |
| Loading a compiled proof can run its code | The final axiom listing also runs in the sandbox |

## Open points

- **Hand-written models are trusted.** `examples/undo-sample` proves a function on a
  model of `Vec::pop`. The gate requires a signature on the model, but nothing
  compares it with the real library yet. That is a job for differential tests.
- **The model is not compared with the compiled code.** The paper's differential
  tests are still to be built.
- **The checks need user namespaces** for the sandbox. A runner that is itself
  sandboxed with them turned off will get exit 3.
- **Only x86_64 Linux** is packaged.
- **The 18 GiB store use** is mostly Charon's Rust toolchain for many targets.

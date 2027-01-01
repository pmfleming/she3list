# Decisions

Choices made while building the first version, where the white paper is silent or
ambiguous. Each can be changed; the ones marked **owner** deserve a look, and the
ones marked **decided by the owner** are settled.

## Contracts

1. **Statement in the attribute or in a file: both work.** The paper leaves this
   to a Phase 0 trial, so `statement` and `statement_file` give the same hash for
   the same text. Drop one after the trial.
2. **All four fields are required at every tier.** A T1 item states formally what
   its tests check. This keeps one rule and makes raising a tier later easy.
3. **`module_contract!` for modules in their own file.** Stable Rust rejects
   attribute macros on `mod name;`, and custom inner attributes are unstable.
4. **The scanner refuses what it cannot see.** A contract inside a macro call,
   behind `cfg_attr`, on test code or under a renamed import is an error, not a
   gap.
5. **Tests name specifications with `#[verifies("id")]`.** The paper says tests
   are linked but not how. An attribute is checked at compile time and is found
   by the same scanner, also inside `proptest!`.

## Hashes

6. **SHA-256 over readable documents.** Each claim hash is the digest of a text
   document kept in the ledger, so a person can read exactly what is signed and
   check it with `sha256sum`.
7. **The statement hash covers identifier, item path, tier, promise, statement,
   and the text of what the statement relies on** (see 44 and 47).
   The paper gives tiers and promises to the human. If the hash covered only the
   formal text, an agent could lower a tier or move an approved contract to an
   easier function. Consequence: moving or renaming the function needs a new
   signature.
8. **The code hash follows names, not resolved calls.** The paper wants "the
   function and everything it calls" and the scanner must not compile. A piece of
   source is included if its name is mentioned anywhere in what is already
   included; impls also when their type or trait is. This includes too much
   rather than too little: a common name such as `new` pulls in every local
   `new`. The cost is an extra re-check, never a missed one. **Known gap:** names
   that a procedural macro invents, such as a derived `FooBuilder`, are not
   followed. The gate still runs the check again, so a result cannot go wrong
   this way, only its staleness mark.
9. **External packages count by version, checksum and features**, limited to the
   ones the crate can reach. Development dependencies do not count.
10. **The contract macros are left out of the code hash.** They return the item
    unchanged, which is tested, and the paper lists them as trusted and
    human-owned. Otherwise every edit to this lens would make every proof stale.
11. **Test code does not count in a code hash.** Items under `#[cfg(test)]` do not
    ship. A test has a hash of its own instead.
12. **One toolchain hash per checker.** An update of Kani must not make Lean
    proofs stale. For `cargo test` it covers rustc, cargo, `tv`, the toolchain
    file, the Cargo configuration in the workspace, profiles and `RUSTFLAGS`.

## Staleness and the gate

13. **Current evidence and a fresh pass are both required.** The gate runs every
    checker again and also requires a passing row for the current hashes. This is
    how "any stale hash means unproved" and "never trust a row" hold together. It
    means that `tv test` must run before `tv gate`, so CI runs the tests twice.
14. **The gate never writes to the ledger.** If it recorded its own run, a second
    run would turn a stale failure into a pass.
15. **Every tier needs a signed approval**, not only T4. The paper says every
    specification is approved. A proof that only lacks it is shown as "proved by
    the kernel, awaiting the owner's approval" by `tv status` and `tv cards`. That
    is a word for the reader: the gate refuses the item. If the proof rests on an
    unsigned hand-written model, the word stays "unproved".
16. **Tiers are not cumulative (decided by the owner, 31 December 2026).** "A higher
    tier negates the need for any lower tier." An item needs the evidence of the
    tier it claims and no other: a proved item needs no test and no bounded check.
    This replaces the first version's literal reading of the paper. The single
    place that says so is `required_evidence` in `tv-policy`.
17. **T0 is not checked by the gate.** It is about whole crates, and the paper's
    CI table lists its checks as separate steps. The gate says so on every run,
    and an item that claims only T0 fails, because nothing about it was checked.
18. **D has no checker**, so an item that claims it fails. The paper adds Quint
    only when a multi-step protocol appears.
19. **Any failing test fails the gate**, linked or not, and so does a test program
    that crashes, exits early or does not compile.
20. **Deleting an approved contract fails the gate until the owner signs its
    retirement (decided by the owner, 31 December 2026).** "Contracts can only be
    retired by me." Deleting a contract is the first cheat the paper lists. The
    only command that retires is `tv approve --retire`, and every reader verifies
    the signature again, so a row or a file without a valid one retires nothing.
    Whoever is in the allowed-signers file counts as the owner, so it should list
    nobody else. Consequence: a branch that does not have a contract yet needs its
    own ledger file, not one shared with a branch where the contract is approved.
21. **A failing or ignored linked test outweighs a passing one.**
22. **A test's result counts only while the test is unchanged** and still names
    the specification.

## Approvals

23. **SSH signatures, made by `ssh-keygen`; one key, kept in the login keyring (decided
    by the owner, 31 December 2026).** No first-party cryptography, passphrases and
    security tokens work, and Git uses the same mechanism. The signature covers the
    statement hash and has a namespace of its own. The key is not made yet. It will be
    one SSH key whose passphrase is an item in the GNOME Login keyring, used as it is
    for now. "Only the owner approves or retires" is therefore a rule for every agent
    and not a lock: a program that runs as the owner could use the key. Stronger
    protection, such as a security token, is put off.
24. **Who may sign is a file outside the ledger and the repository**, because
    agents write to both. CI must supply it from a protected place.
25. **`tv approve` reads the statement from the code**, not from the ledger, so a
    forged row cannot change what is signed.
26. **A key without a passphrase gives a warning, not a refusal.** An agent that
    can run `tv` could equally run `ssh-keygen`, so refusing would protect
    nothing. What would protect is a key that agents cannot use (see 23).
27. **The date of an approval is not signed.** The paper's signature covers the
    statement hash only.

## Ledger

28. **One database per workspace**, held by one process at a time through a lock
    file. Turso's multi-process mode is experimental.
29. **One row per test and version.** A new run with the same hashes replaces the
    result; another version adds a row. That keeps history without a row for each
    run.
30. **`check` rows carry the three hashes** and not only a link to a proof, because
    a bounded check has no proof.
31. **An unknown value or an altered document is an error**, never a default.
32. **A changed test gets a new, unreviewed card.** The old review stays with the
    old version. Tests that cannot be located in the source, such as
    documentation tests, follow the hash of their whole target.
33. **Categories come from the mark on the test, or from a naming rule.** The
    paper's list is "such as", so `behaviour` was added for tests that fit no other
    category. Without it, most imported daemon tests would be miscategorised.
34. **The ledger uses the workspace's Turso**, one version for the daemons, the store
    and the lens. The manifest at the root pins it.

## Running tests

35. **`tv` starts each test program itself, as Cargo's runner**, and reads the log
    that Rust's harness writes to a file. Printed lines are not reliable: output
    from a child process lands inside them. The `--logfile` option is marked
    deprecated; if it goes, every test will report no result and the gate fails.
    `cargo test` runs for one package at a time, in that package's folder. In one
    call for all, Cargo would merge their features, and code would be tested that is
    never installed: GPUI's would change the order of keys in what the daemons send.
    A package may name the Cargo profile its tests need, with `test-profile` in
    `[package.metadata.tv]`. The store does: its tests need an optimised engine, and
    the daemons, which use the same engine, keep Cargo's defaults.
36. **Each checkout builds in its own directory.** Cargo gives two checkouts of the
    same package the same file names. With a shared `CARGO_TARGET_DIR`, Cargo ran
    one checkout's test program for the other, and broken code passed. If the
    build directory is outside the workspace, `tv` adds a part for the checkout.

## One contract format, one set of hashes

37. **The attribute is the only contract format.** The first proof toolchain read
    its own format from doc comments. Now `tv` is the only reader: it writes a
    request folder with the statements and a copy of the source, and the checkers
    read that. Two readers could disagree about what was signed. An experiment
    showed that Charon and Aeneas accept code with the attribute and that it
    leaves no trace in the Lean model.
38. **A T4 statement is one closed Lean proposition**, `∀ …, …`, without a name. The
    theorem's name follows from the identifier (`undo.newest_first` gives
    `contract_undo_newest_first`), so there is nothing else to keep in step. The
    scanner refuses two identifiers that give the same name, and a statement that
    holds a command, a comment, `sorry`, or no mention of the function.
39. **The code hash also follows the names in the statement**, its definitions and
    its harnesses. A claim that `prev` undoes `next` depends on both functions,
    whichever of them carries it.
40. **The toolchain hash of a proof tool covers `flake.lock`, every version, and the
    store path of the checker itself.** The path changes with every tool, dependency,
    flag or script behind it. `lean-check --toolchain` prints the list, and the same
    list must be in the run's report.
41. **The program comes from the flake and nowhere else.** `tv` builds it with
    `nix build --no-update-lock-file` from the files on disk. A flag for another
    binary would be a way to supply a checker that says yes.
42. **Hand-written models are part of the Lean toolchain hash**, all of them. A change
    to one makes every T4 proof of the workspace stale. That is more than needed and
    never less. Re-proving costs machine time, not a signature.
43. **Lean's own libraries, Aeneas and Mathlib are covered by the toolchain hash, not
    by the signature (decided by the owner, 31 December 2026).** A new Aeneas could in
    principle change what `Std.Usize` means. After an update of the tools a new proof is
    enough; statements are not signed again. Asking for all signatures after each update
    would teach people to sign without reading.
44. **A statement's own definitions are signed with it.** A contract names one Lean file
    (`definitions = "specs/undo.lean"`). Its digest is in the signed document, and
    `tv approve` prints its text. Lean itself then lists which hand-written files the
    statement really reaches, before any proof is loaded, and a file that the contract
    does not name refuses the result. The list comes from Lean because a search in the
    text can be fooled.
45. **The chain from signature to kernel is checked at every link.** `tv` copies the
    source, scans the copy again and compares the hashes; the checker verifies the
    digest of every file in the request; its report names the digests of request,
    source, statement and proof; `tv` compares them with what it sent. So the
    statement that was signed, the one the kernel accepted and the one in the
    repository are the same bytes.

## Proofs, bounded checks and models

46. **An answer counts only if the exit code and the report agree.** 0 is a pass and 1 a
    refusal. 2 means that the code could not be translated: recorded as `unsupported`,
    which is neither a pass nor a refutation. Everything else, and every mismatch, is
    a broken tool: `tv prove` records nothing and exits with 2, and the gate fails with
    "tool broken, no verdict". A shell script that dies halfway also exits with 1, so
    the exit code alone is not enough.
47. **A Kani harness is part of the statement.** It decides which inputs are tried and
    what is asserted, so weakening one is weakening the claim. Its text, and that of
    every helper that only Kani compiles, is signed with the contract. The harness
    names the contract with `#[verifies]`, must be in the same package, and settings
    for Kani in `Cargo.toml` are refused, because some of them turn checks off.
48. **An item at T3 needs at least one harness**, all of them must succeed, and each
    must reach all of its covers. A failing harness that names no contract fails the
    gate too, like a failing test.
49. **The proof in force is the last one recorded** for the same three hashes. A failed
    attempt therefore counts against an item until a good proof is recorded again.
    The gate takes the proof from the ledger and has the kernel check it again.
50. **One run for all contracts of a crate.** They share a proof file, and a file that
    does not compile, or that states one theorem differently, proves nothing: then all
    of them fail. A contract that has *no* theorem yet fails alone. The rest are
    checked without it, and the checker names those that it proved. Otherwise a crate
    could record its first proof only together with its last.
51. **A hand-written model is a definition, never an axiom.** It is a file
    `verification/models/<Lean name>.lean` in the workspace. The checker puts it in the
    place of the axiom that Aeneas wrote, as `def name : <Aeneas's type> := @model`, so
    Lean checks that it fits the type derived from the Rust. A definition cannot make
    Lean inconsistent; it can only describe the library wrongly, and that is what the
    signature vouches for.
52. **A model is signed like a statement** (`tv approve <name> --model`), over its whole
    text. The gate fails while any model in the tree is unsigned, and again for every
    item that rests on it. `tv status` and `tv explain` name the models behind a proof
    and call them trusted, not proved. Lean lists which models a statement reaches.
53. **Every document of a run is stored**, with its name, under the check: request,
    report, generated model, statements, proof, axiom list, kernel report, logs. Two
    things are left out because they follow from the code: the copy of the source and
    Charon's intermediate file, which is large.
54. **A proof row names the file it came from** relative to the folder above the proofs
    (`proofs/KitCore/Proof.lean`), so that no user name gets into the ledger.
55. **`tv prove` writes the generated files into the folder with the proofs**, because a
    person needs them to write a proof. Nothing reads them back.

## Portable approvals and cards

56. **One text file for each approval** (`tv approvals export`): what was signed, its
    hash, the name and the signature. It holds nothing that the signature does not
    cover, so it has no date; the ledger gives an imported approval a new one. The
    same approval always gives the same file.
57. **An import takes every file or none.** One file that does not verify means that a
    person should look before any of them counts. The signers file is in neither the
    ledger nor the export.
58. **Imported approvals do not replace checks.** On a fresh ledger `tv prove` and
    `tv test` have to run once before the gate passes, because of decision 13.
59. **A retirement names the statements that it retires.** It would otherwise also cover
    a contract that returns later under the same identifier, is approved, and is
    deleted again. A contract that was never approved cannot be retired.
60. **A review card is for people and is never evidence.** Reviews are not signed and the
    gate does not read them. A card belongs to one version: of a test or harness its
    text, of a proof the statement and the proof file. A new explanation or category
    makes a reviewed card unreviewed, and a card without an explanation cannot be
    reviewed.
61. **A crate says itself which build of it is proved.** With
    `[package.metadata.tv] prove-without-default-features = true` Lean gets the crate
    without its default features, for a core that can be translated beside a layer that
    cannot. The setting is part of the code hash, so changing it makes every proof
    stale. The features still have to be additive: the proof is about the items that
    both builds share. A setting that `tv` does not know is an error.

## Where the proofs live

62. **The proofs and the signed approvals live in this repository, in `proofs/` (decided
    by the owner, 31 December 2026).** They had a repository of their own before. A
    change to the code and the proof it needs are now one change, a checkout has all
    that a check needs, and a branch or a worktree finds its own proofs.
63. **`tv` recognises the folder by its `lakefile.toml`**, since `proofs` is a common name.
    It looks in the workspace and in the folders above it, so that the samples, which
    are workspaces of their own, find it too, but not above the root of the repository:
    `tv prove` writes there. `TV_PROOFS` and `--proofs` name another, and the output says
    which folder is used and why.
64. **Approvals are committed, the signers file is not.** `proofs/approvals` is where
    `tv approvals export` puts them. Whoever can change the repository can delete or
    add a file there, but not make a signature that counts; and a deleted file shows
    up in a review. Nothing reads the folder by itself: an import is a step that
    somebody takes, because it writes to a ledger.

## Known limits

- **The gate cannot notice deleted approvals of deleted contracts.** Whoever can
  write the ledger file can delete rows. Deleting never makes an item that is in
  the code pass, but it can hide that an approved contract was removed. The
  protection is a ledger file that agents cannot write, or review of the diff.
  The approval files in `proofs/approvals` help: their deletion shows up in a review.
- **Tests run as ordinary programs.** A test that is written to deceive the runner
  can do so, because it has the same rights. Review of the test's card is the
  answer to that.
- **Build scripts and macros of a crate run without a sandbox** while Charon, Kani and
  Cargo compile it. Lean, which loads the proofs, does run in one. Code that is
  written to attack the checker is outside what the gate can stop.
- **Reviews carry no signature.** Whoever can write the ledger can claim one.
- **The whole library crate must be translatable** for a proof of one function in it.
  Charon and Aeneas refuse the crate otherwise, and the item is `unsupported`.
- **Path dependencies must be relative**, and an `include_str!` of a file outside its
  package is not copied. Both make the check fail; neither lets a wrong result pass.
- **`tv gate` takes about a minute for each crate with proofs.** Lean loads Mathlib and
  four kernels replay the proof every time.

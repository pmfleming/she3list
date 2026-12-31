# Decisions

Choices made while building the first version, where the white paper is silent or
ambiguous. Each can be changed; the ones marked **owner** deserve a look.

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
7. **The statement hash covers identifier, item path, tier, promise and
   statement.** The paper gives tiers and promises to the human. If the hash
   covered only the formal text, an agent could lower a tier or move an approved
   contract to an easier function. Consequence: moving or renaming the function
   needs a new signature.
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
    specification is approved.
16. **Tiers are cumulative, read literally (owner).** The paper says "each tier
    includes the ones below it". A T4 item therefore needs a linked test, a
    conformance or differential test, a bounded check and a kernel check. The
    single place to relax this is `required_evidence` in `tv-policy`. The word
    "proved" itself follows the paper's two-row rule and does not wait for the
    lower tiers.
17. **T0 is not checked by the gate.** It is about whole crates, and the paper's
    CI table lists its checks as separate steps. The gate says so on every run,
    and an item that claims only T0 fails, because nothing about it was checked.
18. **D has no checker**, so an item that claims it fails. The paper adds Quint
    only when a multi-step protocol appears.
19. **Any failing test fails the gate**, linked or not, and so does a test program
    that crashes, exits early or does not compile.
20. **Deleting an approved contract fails the gate** until a person signs its
    retirement (owner). Deleting a contract is the first cheat the paper lists.
    Consequence: a branch that does not have a contract yet needs its own ledger
    file, not one shared with a branch where the contract is approved.
21. **A failing or ignored linked test outweighs a passing one.**
22. **A test's result counts only while the test is unchanged** and still names
    the specification.

## Approvals

23. **SSH signatures, made by `ssh-keygen` (owner).** No first-party cryptography,
    passphrases and security tokens work, and Git uses the same mechanism. The
    signature covers the statement hash and has a namespace of its own.
24. **Who may sign is a file outside the ledger and the repository**, because
    agents write to both. CI must supply it from a protected place.
25. **`tv approve` reads the statement from the code**, not from the ledger, so a
    forged row cannot change what is signed.
26. **A key without a passphrase gives a warning, not a refusal.** An agent that
    can run `tv` could equally run `ssh-keygen`, so refusing would protect
    nothing. The protection is a key that agents cannot use.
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
34. **Turso is locked at 0.8.3 throughout**, like the daemons, including the crates
    that `turso` would otherwise update to 0.8.4.

## Running tests

35. **`tv` starts each test program itself, as Cargo's runner**, and reads the log
    that Rust's harness writes to a file. Printed lines are not reliable: output
    from a child process lands inside them. The `--logfile` option is marked
    deprecated; if it goes, every test will report no result and the gate fails.
36. **Each checkout builds in its own directory.** Cargo gives two checkouts of the
    same package the same file names. With a shared `CARGO_TARGET_DIR`, Cargo ran
    one checkout's test program for the other, and broken code passed. If the
    build directory is outside the workspace, `tv` adds a part for the checkout.

## Known limits

- **Definitions that a statement imports are not in its hash.** The paper counts
  them as part of what a person reviews. Only the Lean side can list them, so
  this has to be settled with the toolchain (owner). Until then, a changed
  definition does not ask for a new signature.
- **The gate cannot notice deleted approvals of deleted contracts.** Whoever can
  write the ledger file can delete rows. Deleting never makes an item that is in
  the code pass, but it can hide that an approved contract was removed. The
  protection is a ledger file that agents cannot write, or review of the diff.
- **Tests run as ordinary programs.** A test that is written to deceive the runner
  can do so, because it has the same rights. Review of the test's card is the
  answer to that.
- **There is no command yet to store a proof or to fill in a review card.** The
  ledger has the functions: `add_proof`, `record_check` and `update_card`.

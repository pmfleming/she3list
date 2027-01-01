# Signed approvals

What the owner has signed: one text file for each approved contract, each retired
contract and each approved hand-written model. There is none yet, because there is no
signing key yet.

**Only the owner writes here.** Only the owner approves or retires a contract. An agent
never runs `tv approve`, never makes a signing key, and never adds, changes or deletes a
file with an approval. For an agent this is a rule, not a lock; what counts in the end
is the signature, which `tv` checks against a file of allowed signers outside this
repository.

`tv approve` writes a signature into the owner's ledger. These two carry it from there
to here and back:

```sh
tv approvals export proofs/approvals    # from the ledger into this folder
tv approvals import proofs/approvals    # from this folder into a ledger
```

A file is called `<contract>.<kind>.<hash>.<approver>.approval`, where the kind is
`statement`, `retirement` or `model` and the hash is the beginning of what was signed.
It holds the whole text that was signed, its hash, the name and the signature, and
nothing that the signature does not cover. The same approval always gives the same
file. `export` leaves files alone that the ledger does not have, and `import` takes
every file or none.

Do not delete the file of a contract that is gone: the retirement stands beside it.

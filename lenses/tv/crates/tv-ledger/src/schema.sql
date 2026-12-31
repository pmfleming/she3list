-- The verification ledger. Hashes are lowercase SHA-256 in hexadecimal; dates
-- are UTC. A row records evidence and decides nothing: the gate runs every
-- checker again.

-- Every text or file that supports a claim, by content hash. The statement,
-- code and toolchain hashes used below are content hashes of documents here.
CREATE TABLE IF NOT EXISTS document (
    hash        TEXT NOT NULL,
    kind        TEXT NOT NULL,
    content     BLOB NOT NULL,
    created_at  TEXT NOT NULL,
    PRIMARY KEY (hash, kind)
);

-- The latest scan of each specification.
CREATE TABLE IF NOT EXISTS spec (
    id              TEXT PRIMARY KEY,
    item            TEXT NOT NULL,
    statement_hash  TEXT NOT NULL,
    code_hash       TEXT NOT NULL,
    tier            TEXT NOT NULL,
    location        TEXT NOT NULL,
    in_code         INTEGER NOT NULL,
    first_seen_at   TEXT NOT NULL,
    updated_at      TEXT NOT NULL
);

-- A human signature over a statement hash, or over the hash of a retirement
-- document. The row counts only if the signature verifies.
CREATE TABLE IF NOT EXISTS approval (
    statement_hash  TEXT NOT NULL,
    approver        TEXT NOT NULL,
    signature       TEXT NOT NULL,
    approved_at     TEXT NOT NULL,
    PRIMARY KEY (statement_hash, approver)
);

CREATE TABLE IF NOT EXISTS proof (
    id              INTEGER PRIMARY KEY,
    spec_id         TEXT NOT NULL,
    statement_hash  TEXT NOT NULL,
    code_hash       TEXT NOT NULL,
    toolchain_hash  TEXT NOT NULL,
    document_hash   TEXT NOT NULL,
    created_at      TEXT NOT NULL,
    UNIQUE (spec_id, statement_hash, code_hash, toolchain_hash, document_hash)
);

-- The latest result of one checker on one proof or harness, for one set of
-- hashes.
CREATE TABLE IF NOT EXISTS "check" (
    key              TEXT PRIMARY KEY,
    spec_id          TEXT NOT NULL,
    evidence         TEXT NOT NULL,
    proof_id         INTEGER,
    harness          TEXT,
    checker          TEXT NOT NULL,
    checker_version  TEXT NOT NULL,
    statement_hash   TEXT NOT NULL,
    code_hash        TEXT NOT NULL,
    toolchain_hash   TEXT NOT NULL,
    result           TEXT NOT NULL,
    axioms           TEXT NOT NULL,
    detail           TEXT NOT NULL,
    document_hash    TEXT,
    checked_at       TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS check_spec ON "check" (spec_id);

-- The latest result of one test for one set of hashes. A test that names a
-- specification has one row per specification.
CREATE TABLE IF NOT EXISTS test (
    key             TEXT PRIMARY KEY,
    package         TEXT NOT NULL,
    target          TEXT NOT NULL,
    name            TEXT NOT NULL,
    kind            TEXT NOT NULL,
    spec_id         TEXT,
    statement_hash  TEXT,
    code_hash       TEXT,
    toolchain_hash  TEXT NOT NULL,
    test_hash       TEXT NOT NULL,
    result          TEXT NOT NULL,
    log_hash        TEXT NOT NULL,
    run_at          TEXT NOT NULL
);
CREATE INDEX IF NOT EXISTS test_spec ON test (spec_id);

-- One card per version of a proof or test. A changed test gets a new,
-- unreviewed card.
CREATE TABLE IF NOT EXISTS review (
    subject_kind     TEXT NOT NULL,
    subject          TEXT NOT NULL,
    subject_hash     TEXT NOT NULL,
    category         TEXT NOT NULL,
    category_source  TEXT NOT NULL,
    explanation      TEXT,
    explained_by     TEXT,
    state            TEXT NOT NULL,
    reviewer         TEXT,
    reviewed_at      TEXT,
    PRIMARY KEY (subject_kind, subject, subject_hash)
);

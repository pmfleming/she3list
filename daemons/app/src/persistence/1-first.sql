CREATE TABLE app__preferences (
    id TEXT PRIMARY KEY, payload TEXT NOT NULL
) STRICT;
CREATE TABLE app__applications (
    id TEXT PRIMARY KEY, revision INTEGER NOT NULL, payload TEXT NOT NULL
) STRICT;
-- Which catalog the applications belong to. No row: they are being written.
CREATE TABLE app__catalog (
    id INTEGER PRIMARY KEY CHECK(id = 1), revision INTEGER NOT NULL, observed_at INTEGER NOT NULL
) STRICT;
CREATE TABLE app__worker_observation (
    id INTEGER PRIMARY KEY CHECK(id = 1), revision INTEGER NOT NULL, payload TEXT NOT NULL
) STRICT;
CREATE TABLE app__resource_points (
    target_id TEXT NOT NULL,
    timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms >= 0),
    start_ms INTEGER NOT NULL CHECK(start_ms >= 0 AND start_ms <= timestamp_ms),
    payload TEXT NOT NULL,
    -- What summaries are made of, in the order of `summary::METRICS`.
    energy_confidence INTEGER,
    m0_value REAL, m0_peak REAL, m1_value REAL, m1_peak REAL,
    m2_value REAL, m2_peak REAL, m3_value REAL, m3_peak REAL,
    m4_value REAL, m4_peak REAL, m5_value REAL, m5_peak REAL,
    m6_value REAL, m6_peak REAL, m7_value REAL, m7_peak REAL,
    PRIMARY KEY(target_id, timestamp_ms)
) STRICT;
CREATE INDEX app__resource_points_by_time ON app__resource_points(timestamp_ms);
-- Changes when stored points of an application change, and ends its cursors.
CREATE TABLE app__cursor_epochs (
    target_id TEXT PRIMARY KEY, epoch TEXT NOT NULL, last_ms INTEGER NOT NULL
) STRICT;
CREATE TABLE app__energy_points (
    target_id TEXT NOT NULL,
    timestamp_ms INTEGER NOT NULL CHECK(timestamp_ms >= 0),
    energy_mwh REAL NOT NULL CHECK(energy_mwh >= 0),
    energy_source TEXT NOT NULL,
    energy_confidence TEXT NOT NULL,
    PRIMARY KEY(target_id, timestamp_ms)
) STRICT;
CREATE INDEX app__energy_points_by_time ON app__energy_points(timestamp_ms);

-- The open question about the usage history: one row, or none. It is here because the history
-- itself cannot be read then, and what the person has answered outlasts a restart.
CREATE TABLE app__history_question (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    -- Since when the history cannot be read, in Unix milliseconds.
    since_ms INTEGER NOT NULL,
    -- When its file was last written. Another time there is another question.
    last_write_ms INTEGER NOT NULL,
    log_deleted INTEGER NOT NULL CHECK (log_deleted IN (0, 1)),
    -- NULL: nobody has answered. Otherwise since when the person waits.
    waits_since_ms INTEGER
) STRICT;

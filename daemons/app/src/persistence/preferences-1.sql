CREATE TABLE app__preferences (
    id TEXT PRIMARY KEY,
    -- NULL: never chosen. '': the person wants none.
    category TEXT CHECK (category IN ('', 'shell', 'browser', 'code', 'media', 'text')),
    new_workspace INTEGER NOT NULL DEFAULT 0 CHECK (new_workspace IN (0, 1))
) STRICT;

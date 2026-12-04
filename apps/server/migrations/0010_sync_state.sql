CREATE TABLE sync_state (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    epoch TEXT NOT NULL,
    retained_through INTEGER NOT NULL CHECK (retained_through >= 0)
) STRICT;

INSERT INTO sync_state (singleton, epoch, retained_through)
VALUES (1, lower(hex(randomblob(16))), 0);

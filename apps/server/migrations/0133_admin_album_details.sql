ALTER TABLE release_groups ADD COLUMN is_compilation INTEGER NOT NULL DEFAULT 0
    CHECK (is_compilation IN (0, 1));

ALTER TABLE releases ADD COLUMN label TEXT;

-- External download workers extend the built-in Storage node: role and display
-- name are set at pairing, preference and per-node parallelism are owner
-- settings, and capabilities are reported by the node heartbeat.
ALTER TABLE storage_nodes ADD COLUMN role TEXT NOT NULL DEFAULT 'builtin'
    CHECK (role IN ('builtin', 'external'));
ALTER TABLE storage_nodes ADD COLUMN display_name TEXT
    CHECK (display_name IS NULL OR (length(display_name) BETWEEN 1 AND 64
        AND instr(display_name, char(0)) = 0));
ALTER TABLE storage_nodes ADD COLUMN preferred INTEGER NOT NULL DEFAULT 0
    CHECK (preferred IN (0, 1));
ALTER TABLE storage_nodes ADD COLUMN max_concurrent_jobs INTEGER
    CHECK (max_concurrent_jobs IS NULL OR max_concurrent_jobs BETWEEN 1 AND 16);
ALTER TABLE storage_nodes ADD COLUMN capabilities TEXT
    CHECK (capabilities IS NULL OR length(capabilities) <= 4096);

ALTER TABLE storage_pairings ADD COLUMN role TEXT NOT NULL DEFAULT 'builtin'
    CHECK (role IN ('builtin', 'external'));
ALTER TABLE storage_pairings ADD COLUMN display_name TEXT
    CHECK (display_name IS NULL OR (length(display_name) BETWEEN 1 AND 64
        AND instr(display_name, char(0)) = 0));
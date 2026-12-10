-- Local, replaceable hints only. Never sync them as verified canonical links.
CREATE TABLE discovery_source_hints (
    candidate_key TEXT PRIMARY KEY NOT NULL CHECK (length(candidate_key) BETWEEN 1 AND 1000),
    payload TEXT NOT NULL CHECK (json_valid(payload) AND length(CAST(payload AS BLOB)) <= 4096),
    observed_at INTEGER NOT NULL
) STRICT;
CREATE INDEX discovery_source_hints_time_idx ON discovery_source_hints(observed_at);

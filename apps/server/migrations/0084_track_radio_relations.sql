CREATE TABLE recommendation_track_relations (
    seed_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    candidate_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    position INTEGER NOT NULL,
    PRIMARY KEY (seed_id, candidate_id),
    CHECK(seed_id <> candidate_id)
) STRICT;

CREATE TABLE recommendation_track_refresh (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    refresh_after INTEGER NOT NULL
) STRICT;

-- Preserve station IDs, legacy carousels, playback history, streams and receipts.
CREATE TABLE radio_snapshot_config (
    id INTEGER PRIMARY KEY CHECK(id=1),
    target_size INTEGER NOT NULL DEFAULT 50 CHECK(target_size BETWEEN 1 AND 50)
) STRICT;
INSERT INTO radio_snapshot_config (id) VALUES (1);

CREATE TABLE radio_station_snapshots (
    station_id TEXT NOT NULL REFERENCES radio_stations(id) ON DELETE CASCADE,
    revision INTEGER NOT NULL CHECK(revision>=1),
    target_size INTEGER NOT NULL CHECK(target_size BETWEEN 1 AND 50),
    generated_at INTEGER NOT NULL,
    items TEXT NOT NULL CHECK(json_valid(items) AND json_type(items)='array'
        AND json_array_length(items)<=target_size),
    evidence TEXT NOT NULL CHECK(json_valid(evidence) AND json_type(evidence)='object'),
    PRIMARY KEY(station_id,revision)
) STRICT;

ALTER TABLE recommendation_streams ADD COLUMN radio_snapshot_revision INTEGER
    CHECK(radio_snapshot_revision IS NULL OR (radio_snapshot_revision>=1 AND kind='radio'));

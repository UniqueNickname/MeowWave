-- Existing station and snapshot IDs remain unchanged.
CREATE TABLE radio_snapshot_policy (
    seed_kind TEXT PRIMARY KEY NOT NULL CHECK(seed_kind IN ('recording','artist')),
    freshness_days INTEGER NOT NULL DEFAULT 3 CHECK(freshness_days BETWEEN 1 AND 30),
    activity_days INTEGER NOT NULL DEFAULT 30 CHECK(activity_days BETWEEN 1 AND 365)
) STRICT;
INSERT INTO radio_snapshot_policy(seed_kind) VALUES ('recording'),('artist');

ALTER TABLE radio_stations ADD COLUMN snapshot_retry_at INTEGER;
CREATE INDEX radio_snapshot_due ON radio_stations(seed_kind, carousel_updated_at, updated_at, id);

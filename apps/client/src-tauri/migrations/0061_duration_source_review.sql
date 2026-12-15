CREATE TABLE duration_source_reviews (
    device_id TEXT NOT NULL,
    identity_key TEXT NOT NULL,
    recording_id TEXT,
    discovery_id TEXT,
    video_id TEXT NOT NULL,
    title TEXT NOT NULL,
    channel TEXT,
    expected_ms INTEGER NOT NULL CHECK(expected_ms BETWEEN 1 AND 1200000),
    actual_ms INTEGER NOT NULL CHECK(actual_ms BETWEEN 1 AND 1205000),
    rejected INTEGER NOT NULL DEFAULT 0 CHECK(rejected IN (0,1)),
    PRIMARY KEY(device_id,identity_key,video_id)
) STRICT;
ALTER TABLE local_file_queue ADD COLUMN review_mode TEXT
    CHECK(review_mode IS NULL OR review_mode IN ('silence','cut','keep'));

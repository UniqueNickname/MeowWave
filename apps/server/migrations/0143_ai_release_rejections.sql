-- An automatic card identity disproved by complete provider tracklists must
-- not be recreated by an unavailable model/metadata response. Manual
-- decisions are independent and can explicitly override this evidence.
CREATE TABLE artist_release_auto_rejections (
    artist_id TEXT NOT NULL REFERENCES artists(id),
    first_release_id TEXT NOT NULL,
    second_release_id TEXT NOT NULL,
    reason TEXT NOT NULL CHECK(reason = 'track_count'),
    decided_at INTEGER NOT NULL,
    CHECK(first_release_id < second_release_id),
    PRIMARY KEY(artist_id, first_release_id, second_release_id)
) STRICT;

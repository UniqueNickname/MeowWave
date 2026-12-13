CREATE TABLE disliked_artists (
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    artist_id TEXT NOT NULL REFERENCES artists(id) ON DELETE CASCADE,
    PRIMARY KEY (user_id, artist_id)
) STRICT;

CREATE VIEW recommendation_disliked_recordings AS
SELECT DISTINCT d.user_id, c.recording_id
FROM disliked_artists d
JOIN recommendation_credits c ON c.artist_id = d.artist_id AND c.role = 'credited';

CREATE VIEW recommendation_disliked_releases AS
SELECT d.user_id, c.release_id
FROM disliked_artists d JOIN release_credits c ON c.artist_id = d.artist_id
UNION
SELECT d.user_id, t.release_id
FROM recommendation_disliked_recordings d JOIN release_tracks t ON t.recording_id = d.recording_id;

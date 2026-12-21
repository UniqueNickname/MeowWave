-- Discovery records a public relationship, never a credential or an audio URL.
CREATE TABLE monochrome_track_releases (
    track_id TEXT PRIMARY KEY NOT NULL CHECK (
        length(track_id) BETWEEN 1 AND 20 AND track_id NOT GLOB '*[^0-9]*' AND substr(track_id,1,1) BETWEEN '1' AND '9'
    ),
    release_id TEXT NOT NULL CHECK (
        length(release_id) BETWEEN 1 AND 20 AND release_id NOT GLOB '*[^0-9]*' AND substr(release_id,1,1) BETWEEN '1' AND '9'
    ),
    isrc TEXT CHECK (isrc IS NULL OR length(isrc)=12)
) STRICT;

CREATE INDEX track_isrc ON track(isrc) WHERE isrc IS NOT NULL;
CREATE INDEX track_artist ON track(artist_id, id);
CREATE INDEX track_album ON track(album_id, id);

-- TEXT INDEXES
-- Keep title storage in the existing tables and tokenize each kind separately.
CREATE VIRTUAL TABLE track_fts USING fts5(search_title, artist_search, album_search,
    content='track', content_rowid='id', tokenize='unicode61');
CREATE VIRTUAL TABLE artist_fts USING fts5(search_title,
    content='artist', content_rowid='id', tokenize='unicode61');
CREATE VIRTUAL TABLE album_fts USING fts5(search_title,
    content='album', content_rowid='id', tokenize='unicode61');

INSERT INTO track_fts(track_fts) VALUES ('rebuild');
INSERT INTO artist_fts(artist_fts) VALUES ('rebuild');
INSERT INTO album_fts(album_fts) VALUES ('rebuild');
INSERT INTO track_fts(track_fts, rank) VALUES ('integrity-check', 1);
INSERT INTO artist_fts(artist_fts, rank) VALUES ('integrity-check', 1);
INSERT INTO album_fts(album_fts, rank) VALUES ('integrity-check', 1);

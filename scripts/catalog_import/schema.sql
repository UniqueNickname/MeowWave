PRAGMA application_id = 1297564483;
PRAGMA user_version = 1;

CREATE TABLE manifest (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    value TEXT NOT NULL
) STRICT;

CREATE TABLE checkpoint (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    shard INTEGER NOT NULL,
    row_group INTEGER NOT NULL,
    read_rows INTEGER NOT NULL,
    invalid_rows INTEGER NOT NULL
) STRICT;

CREATE TABLE seen (
    external_id TEXT PRIMARY KEY COLLATE BINARY,
    first_digest BLOB NOT NULL,
    last_digest BLOB NOT NULL,
    occurrences INTEGER NOT NULL
) WITHOUT ROWID, STRICT;

CREATE TABLE artist (
    id INTEGER PRIMARY KEY,
    external_id TEXT NOT NULL UNIQUE COLLATE BINARY,
    title TEXT,
    search_title TEXT,
    popularity REAL,
    source_rank INTEGER,
    supplied_genres TEXT,
    genre_index INTEGER,
    mapped_genre TEXT,
    genre_confidence TEXT
) STRICT;

CREATE TABLE album (
    id INTEGER PRIMARY KEY,
    external_id TEXT NOT NULL UNIQUE COLLATE BINARY,
    title TEXT,
    search_title TEXT,
    release_year INTEGER
) STRICT;

CREATE TABLE track (
    id INTEGER PRIMARY KEY,
    external_id TEXT NOT NULL UNIQUE COLLATE BINARY,
    title TEXT NOT NULL,
    search_title TEXT NOT NULL,
    isrc TEXT,
    popularity REAL,
    explicit INTEGER,
    duration_ms INTEGER,
    artist_id INTEGER REFERENCES artist(id),
    album_id INTEGER REFERENCES album(id),
    artist_display TEXT,
    album_display TEXT,
    artist_search TEXT,
    album_search TEXT,
    release_year INTEGER,
    unknown INTEGER NOT NULL
) STRICT;

CREATE TABLE audio_features (
    track_id INTEGER PRIMARY KEY REFERENCES track(id) ON DELETE CASCADE,
    time_signature INTEGER,
    tempo INTEGER,
    key INTEGER,
    mode INTEGER,
    danceability REAL,
    energy REAL,
    loudness REAL,
    speechiness REAL,
    acousticness REAL,
    instrumentalness REAL,
    liveness REAL,
    valence REAL
) STRICT;

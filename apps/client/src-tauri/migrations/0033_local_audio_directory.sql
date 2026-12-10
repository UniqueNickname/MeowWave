CREATE TABLE local_audio_directory (
    singleton INTEGER PRIMARY KEY CHECK (singleton = 1),
    root TEXT NOT NULL
) STRICT;

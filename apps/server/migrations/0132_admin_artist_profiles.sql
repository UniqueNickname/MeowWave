-- Curated display fields are separate from canonical artist identity.
CREATE TABLE admin_artist_profiles (
    artist_id TEXT PRIMARY KEY NOT NULL REFERENCES artists(id),
    display_name TEXT,
    biography TEXT,
    language TEXT
) STRICT;

-- Exact duplicate preview does not scan the alias table.
CREATE INDEX admin_artist_alias_lookup ON names(search_key,entity_id) WHERE kind='artist';

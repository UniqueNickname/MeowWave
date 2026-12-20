-- Per-profile choice pointer. Raster bytes use the existing bounded file cache.
CREATE TABLE catalog_artwork_override_cache (
    cache_key TEXT PRIMARY KEY NOT NULL,
    revision INTEGER NOT NULL CHECK (revision >= 0),
    locked INTEGER NOT NULL CHECK (locked IN (0, 1)),
    selected TEXT
) STRICT;

-- Confirmed Catalog 03 resolutions only. This is sparse profile metadata, not snapshot rows.
CREATE TABLE offline_catalog_links (
    external_id TEXT PRIMARY KEY NOT NULL,
    recording_id TEXT NOT NULL
) STRICT;

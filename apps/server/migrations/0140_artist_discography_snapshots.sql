-- Shared, disposable reconciled artist projections. No account state is stored.
CREATE TABLE artist_discography_snapshots (
    artist_id TEXT PRIMARY KEY NOT NULL,
    context TEXT NOT NULL CHECK (json_valid(context)),
    payload TEXT NOT NULL CHECK (json_valid(payload) AND length(cast(payload AS blob)) <= 1048576),
    observed_at INTEGER NOT NULL,
    refresh_at INTEGER NOT NULL
) STRICT;
CREATE INDEX artist_discography_snapshots_observed
ON artist_discography_snapshots(observed_at DESC, artist_id);

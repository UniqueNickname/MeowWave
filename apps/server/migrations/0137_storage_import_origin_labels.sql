-- Labels arrive with an authorized upload lease and belong to its account.
-- The exact asset may be shared; the supplied free text is not.
ALTER TABLE storage_client_upload_leases ADD COLUMN import_label TEXT
    CHECK (import_label IS NULL OR length(import_label) BETWEEN 1 AND 80);
ALTER TABLE storage_client_upload_leases ADD COLUMN import_label_user_id TEXT REFERENCES users(id) ON DELETE SET NULL;

CREATE TABLE storage_audio_import_labels (
    asset_id TEXT NOT NULL REFERENCES audio_assets(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
    label TEXT NOT NULL CHECK (length(label) BETWEEN 1 AND 80),
    PRIMARY KEY (asset_id, user_id)
) STRICT;

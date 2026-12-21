ALTER TABLE local_audio_import_jobs ADD COLUMN offer_to_storage INTEGER NOT NULL DEFAULT 0
    CHECK (offer_to_storage IN (0, 1));

-- An explicit grant request accompanies a committed, opted-in exact copy
-- once, even if the source folder is imported again or the device restarts.
CREATE TABLE bulk_import_storage_offers (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL,
    sha256 BLOB NOT NULL CHECK (length(sha256) = 32),
    PRIMARY KEY (device_id, recording_id, sha256)
) STRICT;

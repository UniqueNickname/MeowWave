-- An opted-in local import requests its original bytes, not a new provider download.
CREATE TABLE storage_local_import_uploads (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings(id),
    digest TEXT NOT NULL CHECK(length(digest)=64 AND digest NOT GLOB '*[^0-9a-f]*'),
    PRIMARY KEY(user_id,device_id,recording_id),
    FOREIGN KEY(user_id,device_id) REFERENCES devices(user_id,id) ON DELETE CASCADE
) STRICT;
CREATE INDEX storage_local_import_recording ON storage_local_import_uploads(recording_id);

CREATE VIEW storage_local_import_targets AS
WITH RECURSIVE targets(user_id,device_id,recording_id,digest) AS (
    SELECT user_id,device_id,recording_id,digest FROM storage_local_import_uploads
    UNION SELECT t.user_id,t.device_id,r.merged_to,t.digest FROM targets t
    JOIN recordings r ON r.id=t.recording_id WHERE r.merged_to IS NOT NULL
)
SELECT t.* FROM targets t JOIN recordings r ON r.id=t.recording_id WHERE r.merged_to IS NULL;

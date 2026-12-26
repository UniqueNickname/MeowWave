-- A coalesced shared acquisition keeps the preferences of its first admission.
ALTER TABLE storage_jobs ADD COLUMN source_preferences TEXT CHECK (
    source_preferences IS NULL OR (json_valid(source_preferences) AND json_type(source_preferences)='array')
);

CREATE TABLE android_download_requests (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    op_id TEXT NOT NULL,
    request_digest TEXT NOT NULL,
    PRIMARY KEY (user_id,device_id,op_id),
    FOREIGN KEY (user_id,device_id,op_id) REFERENCES storage_download_operations(user_id,device_id,op_id) ON DELETE CASCADE
) STRICT;

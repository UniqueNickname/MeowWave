CREATE TABLE import_jobs_state (
    device_id TEXT PRIMARY KEY NOT NULL,
    payload TEXT NOT NULL CHECK (json_valid(payload) AND json_type(payload) = 'array')
);

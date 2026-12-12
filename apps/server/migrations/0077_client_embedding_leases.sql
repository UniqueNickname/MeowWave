CREATE TABLE embedding_analysis_trusted_devices (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    PRIMARY KEY (user_id, device_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices(user_id, id) ON DELETE CASCADE
) STRICT;

CREATE TABLE embedding_analysis_leases (
    job_id TEXT PRIMARY KEY NOT NULL REFERENCES jobs(id) ON DELETE CASCADE,
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    fence INTEGER NOT NULL CHECK (fence >= 1),
    model_id TEXT NOT NULL,
    model_version TEXT NOT NULL,
    artifact_digest TEXT NOT NULL CHECK (length(artifact_digest) = 64),
    file_digest TEXT NOT NULL CHECK (length(file_digest) = 64),
    outcome TEXT NOT NULL CHECK (outcome IN ('leased', 'complete', 'failed', 'released')),
    result_digest TEXT,
    FOREIGN KEY (user_id, device_id) REFERENCES devices(user_id, id) ON DELETE CASCADE,
    FOREIGN KEY (model_id, model_version) REFERENCES embedding_models(id, version)
) STRICT;

CREATE INDEX embedding_analysis_leases_device_idx ON embedding_analysis_leases(user_id, device_id);
CREATE INDEX embeddings_verified_model_idx ON embeddings(model_id, version, recording_id) WHERE trust = 1;

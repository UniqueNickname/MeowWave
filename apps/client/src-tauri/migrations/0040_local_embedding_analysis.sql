CREATE TABLE local_embedding_analysis (
    device_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES managed_audio(recording_id) ON DELETE CASCADE,
    asset_id TEXT NOT NULL,
    model_key TEXT NOT NULL,
    complete INTEGER NOT NULL CHECK (complete IN (0, 1)),
    retry_after INTEGER NOT NULL,
    PRIMARY KEY (device_id, recording_id, model_key)
) STRICT;

-- Preserve existing single-worker timing samples and add local parallelism.
ALTER TABLE embedding_analysis_timings ADD COLUMN parallelism INTEGER NOT NULL DEFAULT 1
    CHECK (parallelism BETWEEN 1 AND 5);

CREATE TABLE embedding_analysis_settings (
    device_id TEXT PRIMARY KEY NOT NULL,
    parallelism INTEGER NOT NULL CHECK (parallelism BETWEEN 1 AND 5)
) STRICT;

CREATE TABLE embedding_analysis_batch_timings (
    sample_id INTEGER PRIMARY KEY,
    device_id TEXT NOT NULL,
    model_key TEXT NOT NULL,
    parallelism INTEGER NOT NULL CHECK (parallelism BETWEEN 1 AND 5),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms > 0),
    completed INTEGER NOT NULL CHECK (completed BETWEEN 1 AND parallelism)
) STRICT;
CREATE INDEX embedding_analysis_batch_scope
    ON embedding_analysis_batch_timings(device_id,model_key,parallelism,sample_id DESC);

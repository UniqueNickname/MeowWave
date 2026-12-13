-- Local timings only; existing completed rows have no measured duration.
CREATE TABLE embedding_analysis_timings (
    sample_id INTEGER PRIMARY KEY,
    device_id TEXT NOT NULL,
    model_key TEXT NOT NULL,
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms > 0)
) STRICT;

CREATE INDEX embedding_analysis_timings_scope
    ON embedding_analysis_timings(device_id, model_key, sample_id DESC);

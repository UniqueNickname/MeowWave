-- Keep historical timings and user preferences, widen only the checked range.
CREATE TABLE embedding_analysis_settings_new (
    device_id TEXT PRIMARY KEY NOT NULL,
    parallelism INTEGER NOT NULL CHECK (parallelism BETWEEN 1 AND 20)
) STRICT;
INSERT INTO embedding_analysis_settings_new SELECT * FROM embedding_analysis_settings;
DROP TABLE embedding_analysis_settings;
ALTER TABLE embedding_analysis_settings_new RENAME TO embedding_analysis_settings;

CREATE TABLE embedding_analysis_timings_new (
    sample_id INTEGER PRIMARY KEY,
    device_id TEXT NOT NULL,
    model_key TEXT NOT NULL,
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms > 0),
    parallelism INTEGER NOT NULL DEFAULT 1 CHECK (parallelism BETWEEN 1 AND 20)
) STRICT;
INSERT INTO embedding_analysis_timings_new
    (sample_id,device_id,model_key,elapsed_ms,parallelism)
SELECT sample_id,device_id,model_key,elapsed_ms,parallelism FROM embedding_analysis_timings;
DROP TABLE embedding_analysis_timings;
ALTER TABLE embedding_analysis_timings_new RENAME TO embedding_analysis_timings;
CREATE INDEX embedding_analysis_timings_scope
    ON embedding_analysis_timings(device_id,model_key,sample_id DESC);

-- Batch measurements remain historical; rolling completion intervals are separate.
CREATE TABLE embedding_analysis_flow_timings (
    sample_id INTEGER PRIMARY KEY,
    device_id TEXT NOT NULL,
    model_key TEXT NOT NULL,
    parallelism INTEGER NOT NULL CHECK (parallelism BETWEEN 1 AND 20),
    elapsed_ms INTEGER NOT NULL CHECK (elapsed_ms > 0)
) STRICT;
CREATE INDEX embedding_analysis_flow_scope
    ON embedding_analysis_flow_timings(device_id,model_key,parallelism,sample_id DESC);

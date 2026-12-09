-- Реестр моделей эмбеддингов (docs/EMBEDDINGS.md, ADR-19/ADR-20). Manifest фиксирует
-- спецификацию модели (sample rate, каналы, окна, агрегация, L2-нормализация),
-- artifact_digest — hash весов и предобработки: это версионирование эмбеддингов.
-- Модели не сидируются: кандидат laion/clap-htsat-unfused ждёт подтверждения лицензии (T-06).
CREATE TABLE embedding_models (
    id TEXT PRIMARY KEY NOT NULL,
    name TEXT NOT NULL,
    version TEXT NOT NULL,
    dim INTEGER NOT NULL CHECK (dim BETWEEN 1 AND 2048),
    manifest TEXT NOT NULL CHECK (json_valid(manifest) AND json_type(manifest) = 'object'),
    artifact_digest TEXT NOT NULL CHECK (length(artifact_digest) = 64),
    status TEXT NOT NULL DEFAULT 'candidate' CHECK (status IN ('candidate', 'allowed', 'disabled')),
    license TEXT NOT NULL,
    created_at INTEGER NOT NULL,
    updated_at INTEGER NOT NULL,
    UNIQUE (name, version),
    UNIQUE (id, version)
) STRICT;
CREATE INDEX embedding_models_status_idx ON embedding_models (status, name);

-- Векторы записей: float32 little-endian, ровно один вектор на (recording_id, model_id, version) —
-- кеш повторного анализа (docs/EMBEDDINGS.md). Вектор канонический и общий для всех владельцев;
-- FK на recordings без CASCADE (запись не удаляет векторы молча). Составной FK на модель
-- гарантирует, что версия вектора совпадает с версией строки модели.
CREATE TABLE embeddings (
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    model_id TEXT NOT NULL,
    version TEXT NOT NULL,
    dim INTEGER NOT NULL CHECK (dim BETWEEN 1 AND 2048),
    vector BLOB NOT NULL CHECK (length(vector) = dim * 4),
    checksum TEXT NOT NULL CHECK (length(checksum) = 64),
    provenance TEXT NOT NULL CHECK (length(provenance) BETWEEN 1 AND 512),
    created_at INTEGER NOT NULL,
    PRIMARY KEY (recording_id, model_id, version),
    FOREIGN KEY (model_id, version) REFERENCES embedding_models (id, version)
) STRICT;
CREATE INDEX embeddings_recording_idx ON embeddings (recording_id);

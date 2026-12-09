-- Запись вектора через PUT /v1/catalog/recordings/{recording_id}/embedding
-- (docs/EMBEDDINGS.md, ADR-19/ADR-20). Вектор по-прежнему канонический и общий:
-- маршрут добавляет только доверие контрибутора и автора последней публикации.
-- trust: 0 = контрибьютор (обычный аккаунт), 1 = verified (администратор/воркер анализа).
-- Проверенный вектор не перезаписывается менее доверенным контрибутором; при равном
-- доверии публикация идемпотентна и побеждает последний автор (гонка допустима).
ALTER TABLE embeddings ADD COLUMN trust INTEGER NOT NULL DEFAULT 0 CHECK (trust IN (0, 1));
ALTER TABLE embeddings ADD COLUMN updated_by TEXT REFERENCES users (id) ON DELETE SET NULL;

-- Идемпотентность публикации: повтор того же тела под тем же idempotency-key возвращает
-- сохранённый ответ, другое тело под тем же ключом -> 409 IDEMPOTENCY_MISMATCH.
CREATE TABLE embedding_receipts (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    request_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings (id),
    digest BLOB NOT NULL CHECK (length(digest) = 32),
    response TEXT NOT NULL CHECK (json_valid(response)),
    PRIMARY KEY (user_id, device_id, request_id),
    FOREIGN KEY (user_id, device_id) REFERENCES devices (user_id, id)
) STRICT;
CREATE INDEX embedding_receipts_recording_idx ON embedding_receipts (recording_id);

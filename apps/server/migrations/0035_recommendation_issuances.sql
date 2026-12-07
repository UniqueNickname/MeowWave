-- История выдач механизма: выдача не равна прослушиванию (MY_WAVE.md), строки
-- пишутся той же транзакцией, что публикация снимка и выдача батча потока.
-- Мягкие временные исключения (кулдаун волны) читаются по суткам; строки старше
-- окна хранения удаляются при записи.
CREATE TABLE recommendation_issuances (
    user_id TEXT NOT NULL REFERENCES users (id) ON DELETE CASCADE,
    mechanism TEXT NOT NULL CHECK (mechanism IN ('daily_mix', 'weekly_releases', 'thematic', 'wave', 'radio')),
    day TEXT NOT NULL CHECK (length(day) = 10),
    recording_id TEXT NOT NULL,
    issued_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, mechanism, day, recording_id)
) STRICT;
CREATE INDEX recommendation_issuances_owner_idx ON recommendation_issuances (user_id, day DESC);

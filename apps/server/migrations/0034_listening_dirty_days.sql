-- Грязные дни агрегатов слушания (docs/SCHEDULER.md): каждое событие прослушивания
-- помечает затронутый сутки, а задача listening_aggregate пересчитывает такие дни
-- заново из listening_intervals и playback_attempts. Инкрементальная правка перестаёт
-- быть единственным источником истины: расхождение исправляется пакетно.
CREATE TABLE listening_dirty_days (
    user_id TEXT NOT NULL REFERENCES users (id),
    day TEXT NOT NULL CHECK (length (day) = 10),
    marked_at INTEGER NOT NULL,
    PRIMARY KEY (user_id, day)
) STRICT;

CREATE INDEX listening_dirty_days_day ON listening_dirty_days (day, user_id);

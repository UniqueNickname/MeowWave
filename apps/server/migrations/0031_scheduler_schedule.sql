-- Планировщик: единственная строка расписания сервера (id = 1).
-- daily_local_time задаёт границу дневного слота в UTC, backup_local_time
-- резервируется за планировщиком бэкапов. version даёт оптимистичную
-- блокировку админского PUT.

CREATE TABLE schedule_config (
    id INTEGER PRIMARY KEY NOT NULL CHECK (id = 1),
    timezone TEXT NOT NULL CHECK (length(timezone) BETWEEN 1 AND 64),
    daily_local_time TEXT NOT NULL CHECK (daily_local_time GLOB '[0-9][0-9]:[0-9][0-9]'),
    backup_local_time TEXT NOT NULL CHECK (backup_local_time GLOB '[0-9][0-9]:[0-9][0-9]'),
    version INTEGER NOT NULL DEFAULT 1 CHECK (version >= 1),
    updated_at INTEGER NOT NULL
) STRICT;

INSERT INTO schedule_config (id, timezone, daily_local_time, backup_local_time, version, updated_at)
VALUES (1, 'UTC', '05:00', '03:00', 1, 0);

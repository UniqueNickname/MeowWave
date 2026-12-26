-- Unified audio acquisition priority scale: 100 now playing, 80 queue
-- preload, 60 manual download, 40 library/playlist import, 20 background
-- auto-download, 10 background quality upgrade. Legacy values (20 upgrade,
-- 10 device-available, 0 default) are remapped onto the scale in one pass.
UPDATE storage_jobs SET priority = CASE priority WHEN 20 THEN 10 ELSE 20 END;

-- Live playback position per device. The queue claims the now-playing
-- recording, then the next queued tracks, before any other work.
CREATE TABLE storage_playback_presence (
    device_id TEXT NOT NULL,
    position INTEGER NOT NULL,
    recording_id TEXT NOT NULL,
    last_seen INTEGER NOT NULL,
    PRIMARY KEY (device_id, position)
) STRICT;
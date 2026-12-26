-- Each device has one current and one speculative next-track cache intent.
-- Prefetch may not revoke the current playback lease.
ALTER TABLE storage_online_requests RENAME TO storage_online_requests_old;
DROP INDEX storage_online_requests_recording;
CREATE TABLE storage_online_requests (
    device_id TEXT NOT NULL REFERENCES devices(id) ON DELETE CASCADE,
    position INTEGER NOT NULL DEFAULT 0 CHECK(position IN (0,1)),
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    last_seen INTEGER NOT NULL,
    PRIMARY KEY(device_id,position)
) STRICT;
INSERT INTO storage_online_requests(device_id,position,recording_id,last_seen)
SELECT device_id,0,recording_id,last_seen FROM storage_online_requests_old;
DROP TABLE storage_online_requests_old;
CREATE INDEX storage_online_requests_recording ON storage_online_requests(recording_id,last_seen);

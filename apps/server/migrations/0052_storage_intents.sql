-- Persistent, account-independent intent. Metadata publication alone is not an intent.
-- Resolution is required before an audio job can be admitted: a provider ID
-- is not evidence of successful resolution or shared distribution rights.
CREATE TABLE storage_recording_intents (
    recording_id TEXT PRIMARY KEY NOT NULL REFERENCES recordings(id),
    created_at INTEGER NOT NULL
) STRICT;

CREATE TRIGGER storage_recording_intent_enqueue
AFTER INSERT ON storage_recording_intents
BEGIN
    INSERT INTO storage_jobs (id, recording_id, kind, created_at)
    SELECT lower(hex(randomblob(16))), NEW.recording_id, 'resolve', NEW.created_at
    WHERE NOT EXISTS (
        SELECT 1 FROM storage_jobs
        WHERE recording_id = NEW.recording_id AND kind IN ('resolve', 'audio')
          AND status IN ('queued', 'running', 'retry')
    )
    ON CONFLICT DO NOTHING;
END;

CREATE TABLE storage_release_intents (
    release_id TEXT PRIMARY KEY NOT NULL REFERENCES releases(id),
    created_at INTEGER NOT NULL
) STRICT;

CREATE TRIGGER storage_release_intent_enqueue
AFTER INSERT ON storage_release_intents
BEGIN
    INSERT INTO storage_jobs (id, release_id, kind, created_at)
    VALUES (lower(hex(randomblob(16))), NEW.release_id, 'artwork', NEW.created_at)
    ON CONFLICT DO NOTHING;
END;

CREATE TRIGGER storage_like_insert AFTER INSERT ON likes
WHEN NEW.active = 1
BEGIN
    INSERT INTO storage_recording_intents VALUES (NEW.entity_id, NEW.changed_at)
    ON CONFLICT(recording_id) DO NOTHING;
END;

CREATE TRIGGER storage_like_update AFTER UPDATE OF active ON likes
WHEN NEW.active = 1 AND OLD.active = 0
BEGIN
    INSERT INTO storage_recording_intents VALUES (NEW.entity_id, NEW.changed_at)
    ON CONFLICT(recording_id) DO NOTHING;
END;

CREATE TRIGGER storage_availability_insert AFTER INSERT ON device_availability
WHEN NEW.state = 'available'
BEGIN
    INSERT INTO storage_recording_intents VALUES (NEW.recording_id, NEW.checked_at)
    ON CONFLICT(recording_id) DO NOTHING;
END;

CREATE TRIGGER storage_availability_update AFTER UPDATE OF state ON device_availability
WHEN NEW.state = 'available' AND OLD.state <> 'available'
BEGIN
    INSERT INTO storage_recording_intents VALUES (NEW.recording_id, NEW.checked_at)
    ON CONFLICT(recording_id) DO NOTHING;
END;

CREATE TRIGGER storage_playlist_insert AFTER INSERT ON playlist_items
WHEN NEW.deleted_at IS NULL AND EXISTS (
    SELECT 1 FROM playlists WHERE id = NEW.playlist_id AND deleted_at IS NULL
)
BEGIN
    INSERT INTO storage_recording_intents
    VALUES (NEW.recording_id, CAST(unixepoch() AS INTEGER) * 1000)
    ON CONFLICT(recording_id) DO NOTHING;
END;

CREATE TRIGGER storage_playlist_update AFTER UPDATE OF deleted_at ON playlist_items
WHEN NEW.deleted_at IS NULL AND OLD.deleted_at IS NOT NULL AND EXISTS (
    SELECT 1 FROM playlists WHERE id = NEW.playlist_id AND deleted_at IS NULL
)
BEGIN
    INSERT INTO storage_recording_intents
    VALUES (NEW.recording_id, CAST(unixepoch() AS INTEGER) * 1000)
    ON CONFLICT(recording_id) DO NOTHING;
END;

CREATE TRIGGER storage_album_insert AFTER INSERT ON saved_albums
WHEN NEW.active = 1
BEGIN
    INSERT INTO storage_recording_intents
    SELECT t.recording_id, NEW.changed_at FROM release_tracks t
    JOIN releases r ON r.id = t.release_id WHERE r.group_id = NEW.entity_id
    ON CONFLICT(recording_id) DO NOTHING;
    INSERT INTO storage_release_intents
    SELECT id, NEW.changed_at FROM releases WHERE group_id = NEW.entity_id
    ON CONFLICT(release_id) DO NOTHING;
END;

CREATE TRIGGER storage_album_update AFTER UPDATE OF active ON saved_albums
WHEN NEW.active = 1 AND OLD.active = 0
BEGIN
    INSERT INTO storage_recording_intents
    SELECT t.recording_id, NEW.changed_at FROM release_tracks t
    JOIN releases r ON r.id = t.release_id WHERE r.group_id = NEW.entity_id
    ON CONFLICT(recording_id) DO NOTHING;
    INSERT INTO storage_release_intents
    SELECT id, NEW.changed_at FROM releases WHERE group_id = NEW.entity_id
    ON CONFLICT(release_id) DO NOTHING;
END;

CREATE TRIGGER storage_playback_insert AFTER INSERT ON playback_attempts
WHEN NEW.listened_ms > 0 AND NEW.terminal IS NOT 'error'
BEGIN
    INSERT INTO storage_recording_intents VALUES (NEW.recording_id, NEW.started_at)
    ON CONFLICT(recording_id) DO NOTHING;
END;

CREATE TRIGGER storage_playback_update AFTER UPDATE OF listened_ms ON playback_attempts
WHEN NEW.listened_ms > 0 AND NEW.terminal IS NOT 'error'
BEGIN
    INSERT INTO storage_recording_intents VALUES (NEW.recording_id, NEW.started_at)
    ON CONFLICT(recording_id) DO NOTHING;
END;

-- Preserve existing collection intent on upgrade; never enqueue plain catalog rows.
INSERT INTO storage_recording_intents
SELECT entity_id, min(changed_at) FROM likes WHERE active = 1 GROUP BY entity_id
ON CONFLICT(recording_id) DO NOTHING;

INSERT INTO storage_recording_intents
SELECT recording_id, min(checked_at) FROM device_availability
WHERE state = 'available' GROUP BY recording_id
ON CONFLICT(recording_id) DO NOTHING;

INSERT INTO storage_recording_intents
SELECT DISTINCT i.recording_id, 0 FROM playlist_items i
JOIN playlists p ON p.id = i.playlist_id
WHERE i.deleted_at IS NULL AND p.deleted_at IS NULL
ON CONFLICT(recording_id) DO NOTHING;

INSERT INTO storage_recording_intents
SELECT t.recording_id, min(a.changed_at) FROM saved_albums a
JOIN releases r ON r.group_id = a.entity_id
JOIN release_tracks t ON t.release_id = r.id
WHERE a.active = 1 GROUP BY t.recording_id
ON CONFLICT(recording_id) DO NOTHING;

INSERT INTO storage_release_intents
SELECT r.id, min(a.changed_at) FROM saved_albums a
JOIN releases r ON r.group_id = a.entity_id
WHERE a.active = 1 GROUP BY r.id
ON CONFLICT(release_id) DO NOTHING;

INSERT INTO storage_recording_intents
SELECT recording_id, min(started_at) FROM playback_attempts
WHERE listened_ms > 0 AND terminal IS NOT 'error' GROUP BY recording_id
ON CONFLICT(recording_id) DO NOTHING;

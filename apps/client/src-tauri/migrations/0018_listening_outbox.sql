INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
SELECT event_id, 'listening_event', device_id || '/' || event_id, 0, payload
FROM playback_journal
WHERE pending = 1
ORDER BY rowid;

CREATE TRIGGER playback_journal_enqueue
AFTER INSERT ON playback_journal
WHEN NEW.pending = 1
BEGIN
    INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
    VALUES (NEW.event_id, 'listening_event', NEW.device_id || '/' || NEW.event_id, 0, NEW.payload);
END;

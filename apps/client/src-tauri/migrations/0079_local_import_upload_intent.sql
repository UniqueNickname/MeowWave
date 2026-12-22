-- Upgrade already confirmed offers for still present, exact managed audio.
-- Existing ordinary explicit intents remain intact.
INSERT INTO outbox(op_id,kind,entity_id,base_version,payload)
SELECT lower(hex(randomblob(16))),'storage_audio',o.device_id || '/' || o.recording_id,0,
       json_object('action','local_import','digest',lower(hex(o.sha256)))
FROM bulk_import_storage_offers o JOIN managed_audio m
ON m.recording_id=o.recording_id AND m.sha256=o.sha256;

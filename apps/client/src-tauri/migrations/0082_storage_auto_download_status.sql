-- Keep the private durable operation ID even after its outbox receipt, so
-- automatic local transfer can report terminal Server failures as well.
ALTER TABLE storage_audio_sync_sent ADD COLUMN op_id TEXT;

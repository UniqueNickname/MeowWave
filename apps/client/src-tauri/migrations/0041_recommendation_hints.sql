ALTER TABLE provider_observations ADD COLUMN recommendation_discovery_id TEXT;
ALTER TABLE provider_observations ADD COLUMN recommendation_retry_after INTEGER NOT NULL DEFAULT 0;

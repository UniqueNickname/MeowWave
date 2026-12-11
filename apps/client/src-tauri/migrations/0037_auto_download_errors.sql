-- Persist retry failures for automatic downloads as well as manual requests.
ALTER TABLE auto_download_intents ADD COLUMN download_error TEXT;

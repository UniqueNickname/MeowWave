-- A new LRCLIB transport can retry previously incompatible responses once.
-- Keep cached lyrics, manual missing decisions and all unrelated backoff intact.
DELETE FROM lyrics_checks
WHERE provider = 'lrclib'
  AND status = 'retry'
  AND last_error IN ('response', 'response_size');

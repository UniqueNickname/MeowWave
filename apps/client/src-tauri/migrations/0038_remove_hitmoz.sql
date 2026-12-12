-- Retire obsolete provider intents, hints and observations. Keep managed audio.
DELETE FROM pending_source_events WHERE provider = 'hitmoz';
DELETE FROM external_playlist_intents WHERE provider = 'hitmoz';
DELETE FROM provider_observations WHERE provider = 'hitmoz';
DELETE FROM discovery_source_hints WHERE json_extract(payload, '$.provider') = 'hitmoz';

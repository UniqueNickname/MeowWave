-- Image bytes are cached by clients and stored by Storage, never on the API server.
-- Keep release metadata and references to the unchanged artwork HTTP routes.
DROP TABLE artwork_cache;
DROP TABLE artwork_blobs;

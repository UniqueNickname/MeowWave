-- A cover is a reference to existing catalog artwork, never image bytes.
-- NULL preserves pre-migration playlists; 'auto' is an explicit reset.
ALTER TABLE playlists ADD COLUMN cover TEXT;

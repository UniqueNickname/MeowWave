-- Read-only file matching starts with bytes already verified on this device.
CREATE INDEX managed_audio_import_digest ON managed_audio (hex(sha256), size_bytes);

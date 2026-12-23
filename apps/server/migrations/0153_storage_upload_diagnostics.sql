-- Only bounded reason codes from the supplying device; no paths or credentials.
ALTER TABLE storage_client_upload_skips ADD COLUMN reason TEXT
    CHECK (reason IS NULL OR reason IN (
        'copy_unavailable','invalid_endpoint','invalid_offer','network_connect',
        'network_timeout','network_error','invalid_media','upload_rejected',
        'storage_unavailable','claim_conflict','storage_disk_full'
    ));
ALTER TABLE storage_client_upload_skips ADD COLUMN diagnostic_until_ms INTEGER NOT NULL DEFAULT 0;

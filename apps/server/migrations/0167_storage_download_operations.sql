-- Status is visible only to the device/account that submitted durable demand.
CREATE TABLE storage_download_operations (
    user_id TEXT NOT NULL,
    device_id TEXT NOT NULL,
    op_id TEXT NOT NULL,
    recording_id TEXT NOT NULL REFERENCES recordings(id) ON DELETE CASCADE,
    PRIMARY KEY(user_id,device_id,op_id),
    FOREIGN KEY(user_id,device_id) REFERENCES devices(user_id,id) ON DELETE CASCADE
) STRICT;

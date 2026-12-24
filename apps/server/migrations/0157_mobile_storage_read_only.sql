-- Mobile applications only read already-ready Storage objects. Disable
-- legacy per-device mobile opt-in from intermediate builds without deleting
-- a shared file, playlist, like or a desktop's outstanding acquisition.
UPDATE storage_liked_policy
SET enabled = 0
WHERE enabled = 1
  AND EXISTS (
      SELECT 1 FROM devices d
      WHERE d.id = storage_liked_policy.device_id
        AND d.user_id = storage_liked_policy.user_id
        AND d.platform = 'android'
  );

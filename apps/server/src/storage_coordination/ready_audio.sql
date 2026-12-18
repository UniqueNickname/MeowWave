a.verification_state = 'verified' AND o.status = 'ready'
AND EXISTS (SELECT 1 FROM storage_asset_permissions p WHERE p.asset_id = a.id AND p.kind = 'audio')
AND o.object_key = a.sha256 AND o.size_bytes = a.size_bytes AND o.size_bytes > 0
AND ((a.container = 'm4a' AND a.codec IN ('aac','alac'))
  OR (a.container = 'flac' AND a.codec = 'flac')
  OR (a.container = 'mp3' AND a.codec = 'mp3')
  OR (a.container = 'aac' AND a.codec = 'aac')
  OR (a.container = 'ogg' AND a.codec IN ('opus','vorbis'))
  OR (a.container = 'wav' AND a.codec IN ('pcm_u8','pcm_s16le','pcm_s24le','pcm_s32le','pcm_f32le','pcm_f64le')))
AND n.enabled = 1 AND n.revoked_at IS NULL AND n.generation = o.generation
AND NOT EXISTS (SELECT 1 FROM storage_deletions d
  WHERE d.node_id=o.node_id AND d.object_key=o.object_key AND d.completed_at IS NULL)

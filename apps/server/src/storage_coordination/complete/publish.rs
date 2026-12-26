use super::*;
pub(super) async fn permanent(
    tx: &mut Transaction<'_, Sqlite>,
    input: &Complete,
    target: &Target,
    node: &str,
    now: i64,
) -> Result<String, AuthFailure> {
    let asset = save_asset(tx, input, target).await?;
    let (kind, link_sql) = match input.media {
        Media::Audio { .. } => (
            "audio",
            "INSERT INTO storage_audio_objects VALUES (?, ?, ?)
             ON CONFLICT(asset_id, node_id) DO UPDATE SET object_key = excluded.object_key",
        ),
        Media::Artwork { .. } => (
            "artwork",
            "INSERT INTO storage_artwork_objects VALUES (?, ?, ?)
             ON CONFLICT(asset_id, node_id) DO UPDATE SET object_key = excluded.object_key",
        ),
    };
    let changed = sqlx::query(
        "INSERT INTO storage_objects (node_id, object_key, size_bytes, generation, status, verified_at)
         VALUES (?, ?, ?, ?, 'ready', ?)
         ON CONFLICT(node_id, object_key) DO UPDATE SET generation = excluded.generation,
             status = 'ready', verified_at = excluded.verified_at
         WHERE storage_objects.size_bytes = excluded.size_bytes",
    )
    .bind(node)
    .bind(&input.digest)
    .bind(input.size_bytes)
    .bind(input.lease.generation)
    .bind(now)
    .execute(&mut **tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    sqlx::query(link_sql)
        .bind(&asset)
        .bind(node)
        .bind(&input.digest)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO storage_asset_permissions VALUES (?, ?, ?, ?)
         ON CONFLICT(asset_id) DO NOTHING",
    )
    .bind(&asset)
    .bind(kind)
    .bind(&input.provenance)
    .bind(now)
    .execute(&mut **tx)
    .await?;
    Ok(asset)
}

pub(super) async fn cache(
    tx: &mut Transaction<'_, Sqlite>,
    input: &Complete,
    target: &Target,
    node: &str,
    now: i64,
) -> Result<String, AuthFailure> {
    let Media::Audio {
        source_id: Some(source),
        container,
        duration_ms,
        ..
    } = &input.media
    else {
        return Err(AuthFailure::Validation);
    };
    let recording = target
        .recording_id
        .as_deref()
        .ok_or(AuthFailure::Validation)?;
    if !super::super::fallback::valid_audio_source(
        tx,
        recording,
        Some(source),
        target.duration_ms,
        *duration_ms,
        false,
    )
    .await?
    {
        return Err(AuthFailure::Validation);
    }
    let mime = match container.as_str() {
        "m4a" => "audio/mp4",
        "mp3" => "audio/mpeg",
        "flac" => "audio/flac",
        "wav" => "audio/wav",
        "aac" => "audio/aac",
        "ogg" => "audio/ogg",
        _ => return Err(AuthFailure::Validation),
    };
    let policy = super::super::online_cache::policy(tx).await?;
    let used: i64 = sqlx::query_scalar(
        "SELECT coalesce(sum(size_bytes),0) FROM (
       SELECT max(size_bytes) AS size_bytes FROM storage_cache_entries
       WHERE node_id=?1 AND digest<>?2 AND generation=?3 GROUP BY digest)",
    )
    .bind(node)
    .bind(&input.digest)
    .bind(input.lease.generation)
    .fetch_one(&mut **tx)
    .await?;
    if used.saturating_add(input.size_bytes) > policy.limit_bytes {
        return Err(AuthFailure::SyncConflict);
    }
    if input.size_bytes > policy.limit_bytes {
        return Err(AuthFailure::SyncConflict);
    }
    let id:String=sqlx::query_scalar(
        "INSERT INTO storage_cache_entries(id,recording_id,source_id,node_id,generation,digest,
           size_bytes,mime_type,duration_ms,last_accessed_at,expires_at,protected_until)
         VALUES(?,?,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(recording_id,node_id,digest) DO UPDATE SET
          generation=excluded.generation,last_accessed_at=excluded.last_accessed_at,
          expires_at=excluded.expires_at,protected_until=max(protected_until,excluded.protected_until)
         WHERE storage_cache_entries.size_bytes=excluded.size_bytes
           AND storage_cache_entries.mime_type=excluded.mime_type
           AND storage_cache_entries.duration_ms=excluded.duration_ms RETURNING id")
        .bind(Uuid::new_v4().to_string()).bind(recording).bind(source).bind(node)
        .bind(input.lease.generation).bind(&input.digest).bind(input.size_bytes).bind(mime)
        .bind(duration_ms).bind(now).bind(now+policy.ttl_ms).bind(now+60000)
        .fetch_optional(&mut **tx).await?.ok_or(AuthFailure::SyncConflict)?;
    Ok(id)
}

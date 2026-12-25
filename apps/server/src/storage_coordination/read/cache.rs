use super::*;
use crate::auth::Session;
use sqlx::{Sqlite, Transaction};

pub(in crate::storage_coordination) async fn cache_grant(
    state: &StorageState,
    tx: &mut Transaction<'_, Sqlite>,
    session: &Session,
    recording: &str,
    now: i64,
    ttl: i64,
) -> Result<Option<serde_json::Value>, AuthFailure> {
    let candidate: Option<Candidate> = sqlx::query_as(
        "SELECT c.id AS asset_id,n.id AS node_id,n.generation,n.endpoint,
          c.digest AS object_key,c.size_bytes,c.mime_type,c.duration_ms
         FROM storage_cache_entries c JOIN storage_nodes n ON n.id=c.node_id
         WHERE c.recording_id=?1 AND c.expires_at>?2 AND n.enabled=1 AND n.revoked_at IS NULL
           AND n.forgotten=0 AND c.generation=n.generation AND n.last_heartbeat>?3
         ORDER BY c.last_accessed_at DESC,c.id LIMIT 1",
    )
    .bind(recording)
    .bind(now)
    .bind(now - TTL_MS)
    .fetch_optional(&mut **tx)
    .await?;
    let Some(c) = candidate else {
        return Ok(None);
    };
    sqlx::query(
        "UPDATE storage_cache_entries SET last_accessed_at=?1,expires_at=?2,
                   protected_until=max(protected_until,?3)
                 WHERE node_id=?4 AND digest=?5",
    )
    .bind(now)
    .bind(now + ttl)
    .bind(now + TTL_MS + c.duration_ms.unwrap_or_default())
    .bind(&c.node_id)
    .bind(&c.object_key)
    .execute(&mut **tx)
    .await?;
    let source: (String, String) = sqlx::query_as(
        "SELECT s.provider,s.external_key FROM storage_cache_entries c JOIN recording_sources s ON s.id=c.source_id WHERE c.id=?",
    ).bind(&c.asset_id).fetch_one(&mut **tx).await?;
    let origin = meowwave_native_music::MusicProvider::from_name(&source.0).and_then(|provider| {
        meowwave_native_music::audio_provenance::AudioOrigin::descriptor(
            provider,
            &source.1,
            meowwave_native_music::audio_provenance::Method::ProviderDownload,
            Some(now),
        )
    });
    let claims = Claims {
        issuer: state.grant.storage_public_key(),
        scope: "cache:read".into(),
        asset_id: c.asset_id,
        node_id: c.node_id,
        generation: c.generation,
        object_key: c.object_key,
        size_bytes: c.size_bytes,
        mime_type: c.mime_type,
        user_id: session.user.id.clone(),
        device_id: session.device_id.clone(),
        session_id: session.session_id.clone(),
        expires_at_ms: now + TTL_MS,
        audio_object_key: None,
    };
    let payload = serde_json::to_vec(&claims).map_err(|_| AuthFailure::Unavailable)?;
    Ok(Some(
        json!({"ticket":state.grant.sign_storage(&payload),"endpoint":c.endpoint,
        "object_key":claims.object_key,"size_bytes":claims.size_bytes,"mime_type":claims.mime_type,
        "duration_ms":c.duration_ms,"origin":origin,"expires_at_ms":claims.expires_at_ms,"storage_class":"cache"}),
    ))
}

pub(super) async fn authorize_cache(
    tx: &mut Transaction<'_, Sqlite>,
    c: &Claims,
    now: i64,
) -> Result<bool, AuthFailure> {
    let allowed: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
         JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id
         JOIN storage_cache_entries e ON e.id=?1
         WHERE s.id=?2 AND s.user_id=?3 AND s.device_id=?4 AND s.revoked_at IS NULL
           AND s.expires_at>?5 AND d.revoked_at IS NULL AND u.status='active'
           AND e.node_id=?6 AND e.generation=?7 AND e.digest=?8 AND e.size_bytes=?9
           AND e.mime_type=?10 AND e.expires_at>?5)",
    )
    .bind(&c.asset_id)
    .bind(&c.session_id)
    .bind(&c.user_id)
    .bind(&c.device_id)
    .bind(now)
    .bind(&c.node_id)
    .bind(c.generation)
    .bind(&c.object_key)
    .bind(c.size_bytes)
    .bind(&c.mime_type)
    .fetch_one(&mut **tx)
    .await?;
    Ok(allowed)
}

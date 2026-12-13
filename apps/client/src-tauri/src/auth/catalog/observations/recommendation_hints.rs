//! Backfill recommendation-only metadata for already published source observations.
use sqlx::SqliteConnection;

use super::*;

type Pending = (String, String, String, String, i64);

async fn pending_hint(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<Option<Pending>, AuthError> {
    sqlx::query_as(
        "WITH observations AS (
            SELECT * FROM provider_observations
            WHERE device_id = ?1 AND recording_id IS NOT NULL
              AND recommendation_retry_after <= unixepoch()
         ), cached_hints AS (
            SELECT o.operation_id,
                   min(json_extract(h.candidate_key,'$[0]')) AS discovery_id,
                   min(json_extract(h.candidate_key,'$[2]')) AS title
            FROM observations o JOIN discovery_source_hints h
              ON json_extract(h.payload,'$.provider')=o.provider
             AND json_extract(h.payload,'$.external_id')=o.external_key
            WHERE json_extract(o.display_metadata,'$.discovery_id') IS NULL
              AND json_valid(h.candidate_key)
            GROUP BY o.operation_id
            HAVING count(DISTINCT json_extract(h.candidate_key,'$[0]')) = 1
               AND count(DISTINCT json_extract(h.candidate_key,'$[2]')) = 1
         ), candidates AS (
            SELECT o.operation_id, o.payload, o.recording_id, o.like_op,
                   o.recommendation_discovery_id, o.recommendation_retry_after,
                   coalesce(json_extract(o.display_metadata,'$.discovery_id'),h.discovery_id) AS discovery_id,
                   coalesce(json_extract(o.display_metadata,'$.title'),h.title) AS title,
                   coalesce(o.observed_duration_ms,json_extract(o.payload,'$.duration_ms')) AS duration
            FROM observations o LEFT JOIN cached_hints h ON h.operation_id=o.operation_id
         )
         SELECT operation_id, payload, discovery_id, title, duration
         FROM candidates c
         WHERE discovery_id IS NOT NULL AND title IS NOT NULL AND duration > 0
           AND recommendation_discovery_id IS NOT discovery_id
         ORDER BY (like_op IS NOT NULL OR EXISTS(
             SELECT 1 FROM cached_entities l WHERE l.kind='like' AND l.entity_id=c.recording_id
               AND json_extract(l.payload,'$.active')=1
         )) DESC, recommendation_retry_after, operation_id LIMIT 1",
    )
    .bind(device.to_string())
    .fetch_optional(db)
    .await
    .map_err(storage_error)
}

pub(super) async fn flush(
    state: &AuthClient,
    scope: &ProfileScope,
    db: &mut SqliteConnection,
) -> Result<(), AuthError> {
    let pending = pending_hint(db, scope.device).await?;
    let Some((operation, payload, discovery_id, title, duration)) = pending else {
        return Ok(());
    };
    let mut payload: serde_json::Value =
        serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)?;
    // A recommendation hint enriches an already registered source; it
    // cannot also request canonical target linkage.
    if let Some(fields) = payload.as_object_mut() {
        fields.remove("target_recording_id");
    }
    payload["discovery_id"] = json!(discovery_id);
    payload["title"] = json!(title);
    payload["duration_ms"] = json!(duration);
    let request_id = Uuid::new_v4().to_string();
    let mut profile = {
        let current = state.session.lock().await;
        let session = current
            .as_ref()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        if profile_path(&state.data_root, &session.origin, session.user.id) != scope.path
            || session.device != scope.device
        {
            return Err(AuthError::AuthSessionExpired);
        }
        crate::auth::api::ReadProfile::new(session)
    };
    let reply: Result<Recording, AuthError> = profile
        .request(state, "v1/catalog/recordings", 64 * 1024, |url| {
            state
                .http
                .post(url)
                .header("Idempotency-Key", &request_id)
                .json(&payload)
        })
        .await;
    let _lease = hold_profile_scope(state, scope).await?;
    if reply.is_ok() {
        sqlx::query(
            "UPDATE provider_observations SET recommendation_discovery_id = ?
             WHERE operation_id = ?",
        )
        .bind(&discovery_id)
        .bind(&operation)
        .execute(&mut *db)
        .await
        .map_err(storage_error)?;
    } else {
        sqlx::query(
            "UPDATE provider_observations SET recommendation_retry_after = unixepoch() + 900
             WHERE operation_id = ?",
        )
        .bind(&operation)
        .execute(&mut *db)
        .await
        .map_err(storage_error)?;
        if let Err(error) = reply {
            eprintln!(
                "meowwave: recommendation metadata publication failed: {}",
                crate::downloads::error_code(&error)
            );
        }
    }
    Ok(())
}

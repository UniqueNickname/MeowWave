//! Backfill recommendation-only metadata for already published source observations.
use sqlx::SqliteConnection;

use super::*;

pub(super) async fn flush(
    state: &AuthClient,
    scope: &ProfileScope,
    db: &mut SqliteConnection,
) -> Result<(), AuthError> {
    let pending: Option<(String, String, String, String, i64)> = sqlx::query_as(
        "SELECT operation_id, payload, json_extract(display_metadata,'$.discovery_id'),
                json_extract(display_metadata,'$.title'),
                coalesce(observed_duration_ms, json_extract(payload,'$.duration_ms'))
         FROM provider_observations
         WHERE device_id = ? AND recording_id IS NOT NULL
           AND json_extract(display_metadata,'$.discovery_id') IS NOT NULL
           AND json_extract(display_metadata,'$.title') IS NOT NULL
           AND coalesce(observed_duration_ms, json_extract(payload,'$.duration_ms')) > 0
           AND recommendation_discovery_id IS NOT json_extract(display_metadata,'$.discovery_id')
           AND recommendation_retry_after <= unixepoch()
         ORDER BY recommendation_retry_after, operation_id LIMIT 1",
    )
    .bind(scope.device.to_string())
    .fetch_optional(&mut *db)
    .await
    .map_err(storage_error)?;
    let Some((operation, payload, discovery_id, title, duration)) = pending else {
        return Ok(());
    };
    let mut payload: serde_json::Value =
        serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)?;
    payload["discovery_id"] = json!(discovery_id);
    payload["title"] = json!(title);
    payload["duration_ms"] = json!(duration);
    let request_id = Uuid::new_v4().to_string();
    let reply: Result<Recording, AuthError> = {
        let mut current = state.session.lock().await;
        let session = current
            .as_mut()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        if profile_path(&state.data_root, &session.origin, session.user.id) != scope.path
            || session.device != scope.device
        {
            return Err(AuthError::AuthSessionExpired);
        }
        session
            .request_json(state, "v1/catalog/recordings", 64 * 1024, |url| {
                state
                    .http
                    .post(url)
                    .header("Idempotency-Key", &request_id)
                    .json(&payload)
            })
            .await
    };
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

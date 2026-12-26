//! Durable last usable source for a canonical recording. No audio retention.
use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};
use serde_json::json;
use uuid::Uuid;

use super::{AuthClient, AuthError, Recording};
use crate::library::profile_db::open_database;

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

pub(crate) async fn flush(auth: &AuthClient) -> Result<bool, AuthError> {
    let scope = profile_scope(auth).await?;
    flush_pending(auth, &scope, None).await
}

async fn flush_pending(
    auth: &AuthClient,
    scope: &ProfileScope,
    recording: Option<Uuid>,
) -> Result<bool, AuthError> {
    let mut db = open_database(&scope.path).await?;
    let row: Option<(String, String, String, i64, String, String)> = sqlx::query_as(
        "SELECT operation_id,recording_id,title,duration_ms,provider,external_key
         FROM verified_catalog_sources WHERE device_id=?1 AND pending=1
           AND (?2 IS NULL OR recording_id=?2)
           AND (?2 IS NOT NULL OR retry_after<=unixepoch())
         ORDER BY retry_after,operation_id LIMIT 1",
    )
    .bind(scope.device.to_string())
    .bind(recording.map(|id| id.to_string()))
    .fetch_optional(&mut db)
    .await
    .map_err(storage_error)?;
    let Some((operation, recording, title, duration, provider, key)) = row else {
        return Ok(false);
    };
    let body = json!({
        "title":title,"artists":[],"version_kind":"unknown","provenance":"provider_observation",
        "duration_ms":duration,"target_recording_id":recording,
        "source":{"provider":provider,"external_key":key}
    });
    let result: Result<Recording, AuthError> = {
        let mut current = auth.lock_session().await;
        let session = current
            .as_mut()
            .filter(|s| s.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        if crate::library::profile_db::profile_path(
            &auth.data_root,
            &session.origin,
            session.user.id,
        )
        .ok()
        .as_ref()
            != Some(&scope.path)
            || session.device != scope.device
        {
            return Err(AuthError::AuthSessionExpired);
        }
        session
            .request_sync_json(auth, "v1/catalog/recordings", 64 * 1024, |url| {
                auth.http
                    .post(url)
                    .header("Idempotency-Key", &operation)
                    .json(&body)
            })
            .await
    };
    let _lease = hold_profile_scope(auth, scope).await?;
    sqlx::query(
        "UPDATE verified_catalog_sources SET pending=?,retry_after=unixepoch()+60
         WHERE device_id=? AND operation_id=?",
    )
    .bind(result.is_err())
    .bind(scope.device.to_string())
    .bind(&operation)
    .execute(&mut db)
    .await
    .map_err(storage_error)?;
    if let Err(error) = &result {
        eprintln!("meowwave: could not publish verified playback source: {error:?}");
    }
    result.map(|_| true)
}

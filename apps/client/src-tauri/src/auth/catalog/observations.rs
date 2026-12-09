//! Publish source observations after successful native audio open, never during search.
use serde_json::json;
use uuid::Uuid;

mod actions;
pub(crate) use actions::request_external_action;

use super::{
    external::{hold_profile_scope, ProfileScope},
    AuthClient, AuthError, Recording,
};
use crate::{
    auth::sync_snapshot::{open_database, profile_path},
    music::MusicProvider,
};

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

pub(crate) async fn enqueue(
    state: &AuthClient,
    scope: &ProfileScope,
    provider: MusicProvider,
    external_key: &str,
    title: &str,
    duration_ms: Option<u64>,
) -> Result<(), AuthError> {
    let _lease = hold_profile_scope(state, scope).await?;
    let mut db = open_database(&scope.path).await?;
    insert(
        &mut db,
        scope.device,
        provider,
        external_key,
        title,
        duration_ms,
    )
    .await
}

async fn insert(
    db: &mut sqlx::SqliteConnection,
    device: Uuid,
    provider: MusicProvider,
    external_key: &str,
    title: &str,
    duration_ms: Option<u64>,
) -> Result<(), AuthError> {
    if !provider.valid_id(external_key)
        || title.trim().is_empty()
        || title.chars().count() > 300
        || title.chars().any(char::is_control)
    {
        return Err(AuthError::ValidationFailed);
    }
    let mut payload = json!({
        "title": title,
        "artists": [],
        "version_kind": "unknown",
        "provenance": "provider_observation",
        "source": {"provider": provider, "external_key": external_key}
    });
    if let Some(duration) = duration_ms.filter(|duration| *duration > 0) {
        payload["duration_ms"] = json!(duration);
    }
    sqlx::query(
        "INSERT INTO provider_observations
            (device_id, provider, external_key, operation_id, payload)
         VALUES (?, ?, ?, ?, ?)
         ON CONFLICT(device_id, provider, external_key) DO NOTHING",
    )
    .bind(device.to_string())
    .bind(provider.as_str())
    .bind(external_key)
    .bind(Uuid::new_v4().to_string())
    .bind(payload.to_string())
    .execute(db)
    .await
    .map_err(storage_error)?;
    Ok(())
}

pub(crate) async fn flush_one(state: &AuthClient) -> Result<(), AuthError> {
    let mut current = state.session.lock().await;
    let session = current
        .as_mut()
        .filter(|session| session.can_read_offline())
        .ok_or(AuthError::AuthSessionExpired)?;
    let path = profile_path(&state.data_root, &session.origin, session.user.id);
    if !path.exists() {
        return Ok(());
    }
    let mut db = open_database(&path).await?;
    actions::reconcile_likes(&mut db, session.device).await?;
    let pending: Option<(String, String)> = sqlx::query_as(
        "SELECT operation_id, payload FROM provider_observations
         WHERE device_id = ? AND recording_id IS NULL AND next_attempt_at <= unixepoch()
         ORDER BY next_attempt_at, operation_id LIMIT 1",
    )
    .bind(session.device.to_string())
    .fetch_optional(&mut db)
    .await
    .map_err(storage_error)?;
    let Some((operation, payload)) = pending else {
        return Ok(());
    };
    let payload: serde_json::Value =
        serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)?;
    let reply: Result<Recording, AuthError> = session
        .request_json(state, "v1/catalog/recordings", 64 * 1024, |url| {
            state
                .http
                .post(url)
                .header("Idempotency-Key", &operation)
                .json(&payload)
        })
        .await;
    match reply {
        Ok(recording) => {
            sqlx::query("UPDATE provider_observations SET recording_id = ? WHERE operation_id = ?")
                .bind(recording.id.to_string())
                .bind(&operation)
                .execute(&mut db)
                .await
                .map_err(storage_error)?;
            Ok(())
        }
        Err(error) => {
            sqlx::query(
                "UPDATE provider_observations SET next_attempt_at = unixepoch() + 300
                 WHERE operation_id = ?",
            )
            .bind(&operation)
            .execute(&mut db)
            .await
            .map_err(storage_error)?;
            Err(error)
        }
    }
}

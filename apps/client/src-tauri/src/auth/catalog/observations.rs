//! Publish source observations after successful native audio open, never during search.
use serde_json::json;
use sqlx::Connection;
use uuid::Uuid;

mod actions;
mod playlists;
pub(crate) use actions::request_external_action;
pub(crate) use playlists::request;

use super::{
    endpoint,
    external::{hold_profile_scope, ProfileScope},
    send_json_bounded,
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

pub(crate) async fn insert(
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
    let (scope, origin, access) = {
        let current = state.session.lock().await;
        let session = current
            .as_ref()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        (
            ProfileScope {
                path: profile_path(&state.data_root, &session.origin, session.user.id),
                device: session.device,
            },
            session.origin.clone(),
            session.access.clone(),
        )
    };
    if !scope.path.exists() {
        return Ok(());
    }
    let mut db = open_database(&scope.path).await?;
    {
        let _lease = hold_profile_scope(state, &scope).await?;
        let _ = actions::reconcile_likes(&mut db, scope.device).await;
        let _ = playlists::reconcile(&mut db, scope.device).await;
    }
    let pending: Option<(String, String)> = sqlx::query_as(
        "SELECT operation_id, payload FROM provider_observations
         WHERE device_id = ? AND recording_id IS NULL AND next_attempt_at <= unixepoch()
         ORDER BY next_attempt_at, operation_id LIMIT 1",
    )
    .bind(scope.device.to_string())
    .fetch_optional(&mut db)
    .await
    .map_err(storage_error)?;
    let Some((operation, payload)) = pending else {
        return Ok(());
    };
    let payload: serde_json::Value =
        serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)?;
    let url = endpoint(&origin, "v1/catalog/recordings")?;
    // Do not block native playback on a metadata HTTP request. The regular
    // library sync owns token refresh; a failed publication remains durable.
    let reply: Result<Recording, AuthError> = send_json_bounded(
        state
            .http
            .post(url)
            .bearer_auth(access.as_str())
            .header("Idempotency-Key", &operation)
            .json(&payload),
        64 * 1024,
    )
    .await;
    let _lease = hold_profile_scope(state, &scope).await?;
    match reply {
        Ok(recording) => complete(&mut db, &operation, recording.id).await,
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

async fn complete(
    db: &mut sqlx::SqliteConnection,
    operation: &str,
    recording: Uuid,
) -> Result<(), AuthError> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let result = sqlx::query(
        "UPDATE provider_observations SET recording_id = ?
         WHERE operation_id = ? AND (recording_id IS NULL OR recording_id = ?)",
    )
    .bind(recording.to_string())
    .bind(operation)
    .bind(recording.to_string())
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    if result.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    sqlx::query(
        "INSERT INTO playback_journal (event_id,attempt_id,device_id,seq,payload,wall_at)
         SELECT e.event_id,e.attempt_id,e.device_id,e.seq,
                json_set(e.payload,'$.recording_id',p.recording_id),e.wall_at
         FROM pending_source_events e JOIN provider_observations p
           ON (p.device_id,p.provider,p.external_key)=(e.device_id,e.provider,e.external_key)
         WHERE p.operation_id=? ORDER BY e.wall_at,e.attempt_id,e.seq
         ON CONFLICT(event_id) DO NOTHING",
    )
    .bind(operation)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    sqlx::query(
        "DELETE FROM pending_source_events WHERE EXISTS (
            SELECT 1 FROM provider_observations p WHERE p.operation_id=?
            AND (p.device_id,p.provider,p.external_key)=
                (pending_source_events.device_id,pending_source_events.provider,pending_source_events.external_key)
         )",
    )
    .bind(operation)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)
}

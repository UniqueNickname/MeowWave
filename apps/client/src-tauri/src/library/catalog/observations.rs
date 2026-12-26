//! Publish source observations after successful native audio open, never during search.
use crate::library::local_profile::{hold_profile_scope, ProfileScope};
use serde_json::json;
use sqlx::Connection;
use uuid::Uuid;

mod actions;
mod playlists;
mod recommendation_hints;
pub(crate) use actions::request_external_action;
pub(crate) use playlists::request;

use super::{AuthClient, AuthError, Recording};
use crate::{
    library::profile_db::{open_database, profile_path},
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
    .await?;
    #[cfg(windows)]
    state.wake.notice(crate::profile_work::wake::Lane::Reports);
    Ok(())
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
    .execute(&mut *db)
    .await
    .map_err(storage_error)?;
    if let Some(duration) = duration_ms.filter(|duration| (1..=1_200_000).contains(duration)) {
        sqlx::query("UPDATE provider_observations SET observed_duration_ms=? WHERE device_id=? AND provider=? AND external_key=?")
            .bind(duration as i64)
            .bind(device.to_string())
            .bind(provider.as_str())
            .bind(external_key)
            .execute(db)
            .await
            .map_err(storage_error)?;
    }
    Ok(())
}

pub(crate) async fn flush_one(state: &AuthClient) -> Result<bool, AuthError> {
    let scope = crate::library::local_profile::profile_scope(state).await?;
    if !scope.path.exists() {
        return Ok(false);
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
           AND (download_requested=0 OR download_error IS NULL)
         ORDER BY download_requested DESC, next_attempt_at, operation_id LIMIT 1",
    )
    .bind(scope.device.to_string())
    .fetch_optional(&mut db)
    .await
    .map_err(storage_error)?;
    let Some((operation, payload)) = pending else {
        return recommendation_hints::flush(state, &scope, &mut db).await;
    };
    let payload: serde_json::Value =
        serde_json::from_str(&payload).map_err(|_| AuthError::SyncStorageUnavailable)?;
    // Background publication must refresh an expired access token just like
    // other catalog requests. Keep the profile check and request under the
    // same session lock; never publish another profile's observation.
    let reply: Result<Recording, AuthError> = {
        let mut current = state.lock_session().await;
        let session = current
            .as_mut()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        if profile_path(&state.data_root, &session.origin, session.user.id)
            .ok()
            .as_ref()
            != Some(&scope.path)
            || session.device != scope.device
        {
            return Err(AuthError::AuthSessionExpired);
        }
        session
            .request_sync_json(state, "v1/catalog/recordings", 64 * 1024, |url| {
                state
                    .http
                    .post(url)
                    .header("Idempotency-Key", &operation)
                    .json(&payload)
            })
            .await
    };
    let _lease = hold_profile_scope(state, &scope).await?;
    match reply {
        Ok(recording) => {
            complete(&mut db, &operation, recording.id).await?;
            state
                .wake
                .notice(crate::profile_work::wake::Lane::Downloads);
            Ok(true)
        }
        Err(error) => {
            sqlx::query(
                "UPDATE provider_observations SET next_attempt_at = unixepoch() + 60,
                 download_error = ? WHERE operation_id = ?",
            )
            .bind(crate::downloads::error_code(&error))
            .bind(&operation)
            .execute(&mut db)
            .await
            .map_err(storage_error)?;
            eprintln!(
                "meowwave: catalog observation publication failed: {}",
                crate::downloads::error_code(&error)
            );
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
        "UPDATE provider_observations SET recording_id = ?, download_error = NULL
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_events_promote_once_and_keep_other_devices_pending() {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("profile.sqlite");
            let mut db = open_database(&path).await.unwrap();
            let [device, other, provisional, canonical, event, attempt] =
                std::array::from_fn(|_| Uuid::new_v4());
            for owner in [device, other] {
                insert(
                    &mut db,
                    owner,
                    MusicProvider::Youtube,
                    "abcdefghijk",
                    "Track",
                    Some(1000),
                )
                .await
                .unwrap();
                let event_id = if owner == device {
                    event
                } else {
                    Uuid::new_v4()
                };
                let attempt_id = if owner == device {
                    attempt
                } else {
                    Uuid::new_v4()
                };
                sqlx::query(
                    "INSERT INTO pending_source_events
                     (event_id,attempt_id,device_id,provider,external_key,seq,payload,wall_at)
                     VALUES (?,?,?,'youtube','abcdefghijk',1,?,0)",
                )
                .bind(event_id.to_string())
                .bind(attempt_id.to_string())
                .bind(owner.to_string())
                .bind(json!({"recording_id":provisional}).to_string())
                .execute(&mut db)
                .await
                .unwrap();
            }
            let op: String = sqlx::query_scalar(
                "SELECT operation_id FROM provider_observations WHERE device_id=?",
            )
            .bind(device.to_string())
            .fetch_one(&mut db)
            .await
            .unwrap();
            db.close().await.unwrap();
            let mut db = open_database(&path).await.unwrap();
            complete(&mut db, &op, canonical).await.unwrap();
            complete(&mut db, &op, canonical).await.unwrap();
            let rows: Vec<(String, String)> = sqlx::query_as(
                "SELECT event_id,json_extract(payload,'$.recording_id') FROM playback_journal",
            )
            .fetch_all(&mut db)
            .await
            .unwrap();
            assert_eq!(rows, [(event.to_string(), canonical.to_string())]);
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM outbox")
                    .fetch_one(&mut db)
                    .await
                    .unwrap(),
                1
            );
            assert_eq!(
                sqlx::query_scalar::<_, String>("SELECT device_id FROM pending_source_events")
                    .fetch_one(&mut db)
                    .await
                    .unwrap(),
                other.to_string()
            );
            assert_eq!(
                complete(&mut db, &op, Uuid::new_v4()).await,
                Err(AuthError::SyncConflict)
            );
        });
    }
}

//! Durable last usable source for a canonical recording. No audio retention.
use crate::library::local_profile::{hold_profile_scope, profile_scope, ProfileScope};
use serde_json::json;
use uuid::Uuid;

use super::{
    external::{ResolvedSource, SourceInput},
    AuthClient, AuthError, Recording,
};
use crate::{library::profile_db::open_database, music::MusicProvider};

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

fn verified_duration(expected: Option<u64>, observed: Option<u64>) -> Option<u64> {
    let duration = observed.filter(|value| *value > 0).or(expected)?;
    if !(1..=1_205_000).contains(&duration)
        || expected.is_some_and(|expected| expected.abs_diff(duration) > 5000)
    {
        return None;
    }
    Some(duration)
}

pub(crate) async fn remember(
    auth: &AuthClient,
    resolved: &ResolvedSource,
    observed: Option<u64>,
) -> Result<(), AuthError> {
    let duration =
        verified_duration(resolved.duration_ms, observed).ok_or(AuthError::ValidationFailed)?;
    let _lease = hold_profile_scope(auth, &resolved.scope).await?;
    let mut db = open_database(&resolved.scope.path).await?;
    sqlx::query(
        "INSERT INTO verified_catalog_sources
         (device_id,recording_id,title,artist,duration_ms,provider,external_key,operation_id,pending)
         VALUES (?,?,?,?,?,?,?,?,?)
         ON CONFLICT(device_id,recording_id) DO UPDATE SET
         title=excluded.title,artist=excluded.artist,duration_ms=excluded.duration_ms,
         provider=excluded.provider,external_key=excluded.external_key,
         operation_id=excluded.operation_id,pending=excluded.pending,retry_after=0
         WHERE verified_catalog_sources.provider<>excluded.provider
            OR verified_catalog_sources.external_key<>excluded.external_key
            OR verified_catalog_sources.pending=0 AND verified_catalog_sources.retry_after<=unixepoch()",
    )
    .bind(resolved.scope.device.to_string())
    .bind(resolved.recording.to_string())
    .bind(&resolved.title)
    .bind(&resolved.artist)
    .bind(duration as i64)
    .bind(resolved.source.provider.as_str())
    .bind(&resolved.source.external_key)
    .bind(Uuid::new_v4().to_string())
    .bind(resolved.source.provider != MusicProvider::Bandcamp)
    .execute(&mut db)
    .await
    .map_err(storage_error)?;
    #[cfg(windows)]
    if resolved.source.provider != MusicProvider::Bandcamp {
        auth.wake.notice(crate::profile_work::wake::Lane::Reports);
    }
    Ok(())
}

pub(crate) async fn read(scope: &ProfileScope, recording: Uuid) -> Option<ResolvedSource> {
    let mut db = open_database(&scope.path).await.ok()?;
    let (title, artist, duration, provider, key, pending): (String, Option<String>, i64, String, String, bool) =
        sqlx::query_as(
            "SELECT title,artist,duration_ms,provider,external_key,pending FROM verified_catalog_sources
             WHERE device_id=? AND recording_id=?",
        )
        .bind(scope.device.to_string())
        .bind(recording.to_string())
        .fetch_optional(&mut db)
        .await
        .ok()??;
    let provider = MusicProvider::from_name(&provider)?;
    if !provider.valid_id(&key) {
        return None;
    }
    Some(ResolvedSource {
        recording,
        title,
        artist,
        duration_ms: u64::try_from(duration).ok(),
        source: SourceInput {
            provider,
            external_key: key,
        },
        scope: scope.clone(),
        registered: !pending && provider != MusicProvider::Bandcamp,
    })
}

pub(crate) async fn flush(auth: &AuthClient) -> Result<bool, AuthError> {
    let scope = profile_scope(auth).await?;
    flush_pending(auth, &scope, None).await
}

pub(crate) async fn publish(auth: &AuthClient, resolved: &ResolvedSource) -> Result<(), AuthError> {
    flush_pending(auth, &resolved.scope, Some(resolved.recording))
        .await
        .map(|_| ())
        .map_err(AuthError::without_retry_after)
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
        ) != scope.path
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

#[cfg(test)]
mod tests {
    use super::verified_duration;

    #[test]
    fn opening_without_native_duration_uses_matched_metadata() {
        assert_eq!(verified_duration(Some(100_000), None), Some(100_000));
        assert_eq!(verified_duration(Some(100_000), Some(0)), Some(100_000));
        assert_eq!(
            verified_duration(Some(100_000), Some(102_000)),
            Some(102_000)
        );
        assert_eq!(verified_duration(Some(100_000), Some(106_000)), None);
        assert_eq!(verified_duration(None, None), None);
    }
}

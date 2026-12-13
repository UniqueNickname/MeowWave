//! Profile-local source descriptors discovered without opening audio.
use uuid::Uuid;

use super::{
    external::{hold_profile_scope, PlaybackSearch, ProfileScope, ResolvedSource, SourceInput},
    AuthClient, AuthError,
};
use crate::{
    auth::sync_snapshot::open_database,
    music::{ExternalTrack, MusicProvider},
};

pub(crate) async fn read(scope: &ProfileScope, recording: Uuid) -> Option<ResolvedSource> {
    let mut db = open_database(&scope.path).await.ok()?;
    let (title, artist, duration, provider, key): (String, String, i64, String, String) =
        sqlx::query_as(
            "SELECT title,artist,duration_ms,provider,external_key
             FROM prefetched_catalog_sources WHERE device_id=? AND recording_id=?",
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
        artist: Some(artist),
        duration_ms: u64::try_from(duration).ok(),
        source: SourceInput {
            provider,
            external_key: key,
        },
        scope: scope.clone(),
        registered: false,
    })
}

pub(crate) async fn remember(
    auth: &AuthClient,
    target: &PlaybackSearch,
    candidate: &ExternalTrack,
) -> Result<(), AuthError> {
    let _lease = hold_profile_scope(auth, &target.scope).await?;
    let mut db = open_database(&target.scope.path).await?;
    sqlx::query(
        "INSERT INTO prefetched_catalog_sources
         (device_id,recording_id,title,artist,duration_ms,provider,external_key)
         VALUES (?,?,?,?,?,?,?) ON CONFLICT(device_id,recording_id) DO UPDATE SET
         title=excluded.title,artist=excluded.artist,duration_ms=excluded.duration_ms,
         provider=excluded.provider,external_key=excluded.external_key",
    )
    .bind(target.scope.device.to_string())
    .bind(target.recording.to_string())
    .bind(&target.title)
    .bind(&target.artist)
    .bind(target.duration_ms as i64)
    .bind(candidate.provider.as_str())
    .bind(&candidate.external_id)
    .execute(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(())
}

pub(crate) async fn forget(auth: &AuthClient, resolved: &ResolvedSource) {
    let Ok(_lease) = hold_profile_scope(auth, &resolved.scope).await else {
        return;
    };
    let Ok(mut db) = open_database(&resolved.scope.path).await else {
        return;
    };
    let _ = sqlx::query(
        "DELETE FROM prefetched_catalog_sources
         WHERE device_id=? AND recording_id=? AND provider=? AND external_key=?",
    )
    .bind(resolved.scope.device.to_string())
    .bind(resolved.recording.to_string())
    .bind(resolved.source.provider.as_str())
    .bind(&resolved.source.external_key)
    .execute(&mut db)
    .await;
}

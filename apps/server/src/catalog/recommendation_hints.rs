//! Independently fetched metadata for recommendations on source-only recordings.
use axum::http::HeaderMap;
use serde_json::json;
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{artist_identity, search_key, sources::SourceInput, Catalog};
use crate::{
    auth::{now_ms, require_active, AuthFailure},
    metadata::deezer::{DiscoveryQuery, DiscoveryTrack, Scope},
};

pub(super) async fn fetch(
    catalog: &Catalog,
    headers: &HeaderMap,
    source: &SourceInput,
    id: &str,
    title: &str,
    duration: Option<i64>,
) -> Result<Option<DiscoveryTrack>, AuthFailure> {
    let mut tx = catalog.database.begin().await?;
    let account = require_active(&mut *tx, headers).await?;
    let source_recording = source.find(&mut tx).await?.ok_or(AuthFailure::Validation)?;
    let recording = super::resolve_track(&mut tx, &source_recording)
        .await?
        .ok_or(AuthFailure::TrackNotFound)?
        .id
        .to_string();
    let stored_duration: Option<i64> =
        sqlx::query_scalar("SELECT duration_ms FROM recordings WHERE id = ?")
            .bind(&recording)
            .fetch_one(&mut *tx)
            .await?;
    let previous: Option<String> = sqlx::query_scalar(
        "SELECT discovery_id FROM recommendation_recording_hints WHERE recording_id = ?",
    )
    .bind(&recording)
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    if previous.as_deref() == Some(id) {
        return Ok(None);
    }
    if previous.is_some() {
        return Err(AuthFailure::Conflict);
    }
    catalog
        .discovery_recording_attempts
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(account.user_id, 60, std::time::Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    let result = super::metadata_api::discovery::resolve(
        catalog,
        DiscoveryQuery {
            q: None,
            scope: Scope::Recording,
            id: Some(id.to_owned()),
            offset: 0,
        },
    )
    .await
    .map_err(|_| AuthFailure::Unavailable)?;
    let track = result
        .tracks
        .into_iter()
        .find(|track| track.id == id)
        .ok_or(AuthFailure::Validation)?;
    if !matches_observation(&track, title, duration)
        || stored_duration.is_some_and(|ms| {
            u64::try_from(ms).is_ok_and(|ms| ms.abs_diff(track.duration_ms) > 5000)
        })
    {
        return Err(AuthFailure::Validation);
    }
    Ok(Some(track))
}

fn matches_observation(track: &DiscoveryTrack, title: &str, duration: Option<i64>) -> bool {
    search_key(&track.title) == search_key(title)
        && duration
            .and_then(|ms| u64::try_from(ms).ok())
            .is_some_and(|ms| ms.abs_diff(track.duration_ms) <= 5000)
}

pub(super) async fn store(
    db: &mut SqliteConnection,
    recording: &str,
    track: DiscoveryTrack,
    user: &str,
) -> Result<(), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let artist = artist_identity::import(db, track.artist).await?;
    let inserted = sqlx::query(
        "INSERT INTO recommendation_recording_hints VALUES (?, ?, ?, ?)
         ON CONFLICT(recording_id) DO NOTHING",
    )
    .bind(recording)
    .bind(&track.id)
    .bind(&artist.id)
    .bind(now)
    .execute(&mut *db)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }
    let mut value = json!({"discovery_id": track.id});
    if let Some(album) = track.album {
        value["album_id"] = json!(album.id);
        value["album_title"] = json!(album.title);
        if let Some(artwork) = album.artwork {
            value["artwork_url"] = json!(artwork);
        }
    }
    sqlx::query(
        "INSERT INTO metadata_evidence (id,kind,entity_id,field,value,origin,confidence,observed_at)
         VALUES (?, 'recording', ?, 'metadata', ?, ?, 1, ?)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(recording)
    .bind(value.to_string()).bind(super::metadata_api::discovery::origin(&track.id))
    .bind(now)
    .execute(&mut *db)
    .await?;
    super::projection::publish_update(db, recording, now).await?;
    // The existing daily job may have succeeded before the artist was known.
    sqlx::query(
        "UPDATE jobs SET status = 'queued', attempt = 0, error_code = NULL, next_attempt_at = ?
         WHERE kind = 'radio_seeds' AND scope = ? AND status = 'succeeded'
           AND slot = (SELECT max(slot) FROM jobs WHERE kind = 'radio_seeds' AND scope = ?)",
    )
    .bind(now)
    .bind(user)
    .bind(user)
    .execute(&mut *db)
    .await?;
    eprintln!("Recommendation discovery: recovered an artist for a source observation");
    Ok(())
}

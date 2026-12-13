//! Profile-scoped summary and explicit retry of unresolved local downloads.
use serde::Serialize;
use tauri::{command, State};

use crate::auth::{lyrics_profile::LyricsProfile, AuthClient};

use super::LyricsError;

#[derive(Serialize)]
pub struct LibraryStatus {
    total: i64,
    found: i64,
    missing: i64,
    pending: i64,
    retry: i64,
    timing_samples: i64,
    average_lookup_ms: Option<i64>,
    estimated_remaining_ms: Option<i64>,
    tracks: Vec<LibraryTrack>,
}

#[derive(Serialize, sqlx::FromRow)]
struct LibraryTrack {
    recording_id: String,
    phase: String,
}

#[command]
pub async fn lyrics_library_status(
    auth: State<'_, AuthClient>,
) -> Result<LibraryStatus, LyricsError> {
    let mut profile = LyricsProfile::open(&auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    let (total, found, missing, retry): (i64, i64, i64, i64) = sqlx::query_as(
        "WITH status AS (
            SELECT a.recording_id, EXISTS(
                SELECT 1 FROM text_cache c WHERE c.recording_id=a.recording_id
                AND c.provider='lrclib' AND c.version='2' AND c.locale='und'
                AND (c.expires_at IS NULL OR c.expires_at > ?1)
                AND json_valid(c.payload)
            ) AS found, EXISTS(
                SELECT 1 FROM lyrics_checks l WHERE l.recording_id=a.recording_id
                AND l.provider='lrclib' AND l.status='missing'
            ) AS missing, EXISTS(
                SELECT 1 FROM lyrics_checks l WHERE l.recording_id=a.recording_id
                AND l.provider='lrclib' AND l.status='retry'
            ) AS retry FROM managed_audio a
         )
         SELECT COUNT(*), COALESCE(SUM(found),0),
            COALESCE(SUM(CASE WHEN found=0 THEN missing ELSE 0 END),0),
            COALESCE(SUM(CASE WHEN found=0 AND missing=0 THEN retry ELSE 0 END),0) FROM status",
    )
    .bind(super::lookup::now())
    .fetch_one(&mut profile.database)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    let tracks = sqlx::query_as(
        "SELECT a.recording_id, CASE WHEN EXISTS(
            SELECT 1 FROM text_cache c WHERE c.recording_id=a.recording_id
            AND c.provider='lrclib' AND c.version='2' AND c.locale='und'
            AND (c.expires_at IS NULL OR c.expires_at > ?1) AND json_valid(c.payload)
         ) THEN 'found' WHEN l.status='missing' THEN 'missing'
           WHEN l.status='retry' THEN 'retry' ELSE 'queued' END AS phase
         FROM managed_audio a LEFT JOIN lyrics_checks l
            ON l.recording_id=a.recording_id AND l.provider='lrclib'
         ORDER BY CASE phase WHEN 'queued' THEN 0 WHEN 'retry' THEN 1 ELSE 2 END,
            a.saved_at DESC, a.recording_id LIMIT 40",
    )
    .bind(super::lookup::now())
    .fetch_all(&mut profile.database)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    let device = profile.scope.device;
    let (timing_samples, average_lookup_ms, cycle_ms) =
        super::timing::read(&mut profile.database, device)
            .await
            .map_err(|_| LyricsError::LyricsUnavailable)?;
    let pending = total - found - missing;
    Ok(LibraryStatus {
        total,
        found,
        missing,
        pending,
        retry,
        timing_samples,
        average_lookup_ms,
        estimated_remaining_ms: super::timing::estimate(pending, cycle_ms),
        tracks,
    })
}

#[command]
pub async fn lyrics_retry_missing(auth: State<'_, AuthClient>) -> Result<(), LyricsError> {
    let mut profile = LyricsProfile::open(&auth, None)
        .await
        .map_err(|_| LyricsError::LyricsUnavailable)?;
    sqlx::query(
        "UPDATE lyrics_checks SET next_attempt_at=0, failures=0
         WHERE provider='lrclib' AND status IN ('missing', 'retry')
         AND recording_id IN (SELECT recording_id FROM managed_audio)",
    )
    .execute(&mut profile.database)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    Ok(())
}

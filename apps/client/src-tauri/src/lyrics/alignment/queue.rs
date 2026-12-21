//! Durable Windows-device queue. Call under a verified local profile lease,
//! and serialize actual worker lifetimes process-wide (including cancellation).
//! Only proof hashes, metadata and numeric derived timings are persisted here.
use meowwave_native_music::lyrics::LyricsQuery;
use serde::{Deserialize, Serialize};
use sqlx::{sqlite::SqliteRow, Connection, Row, SqliteConnection};
use uuid::Uuid;

mod types;
pub(super) use types::*;

const MAX_HISTORY: i64 = 128;
const MAX_ACTIVE: i64 = 24;

fn view(row: &SqliteRow) -> Result<JobView, QueueError> {
    let id: &str = row.try_get("id")?;
    let recording: &str = row.try_get("recording_id")?;
    Ok(JobView {
        id: Uuid::parse_str(id).map_err(|_| QueueError::StorageUnavailable)?,
        recording_id: Uuid::parse_str(recording).map_err(|_| QueueError::StorageUnavailable)?,
        title: row.try_get("title")?,
        state: row.try_get("state")?,
        error: row.try_get("error")?,
        confidence: row.try_get("confidence")?,
        coverage: row.try_get("coverage")?,
    })
}

async fn get(db: &mut SqliteConnection, id: Uuid) -> Result<JobView, QueueError> {
    let row = sqlx::query("SELECT * FROM local_lyrics_alignment WHERE id = ?")
        .bind(id.to_string())
        .fetch_optional(db)
        .await?
        .ok_or(QueueError::NotFound)?;
    view(&row)
}

#[cfg(test)]
pub(super) async fn list(db: &mut SqliteConnection) -> Result<Vec<JobView>, QueueError> {
    sqlx::query(
        "SELECT id, recording_id, title, state, error, confidence, coverage
         FROM local_lyrics_alignment ORDER BY created_at DESC, rowid DESC LIMIT ?",
    )
    .bind(MAX_HISTORY)
    .fetch_all(db)
    .await?
    .iter()
    .map(view)
    .collect()
}

pub(super) async fn status(
    db: &mut SqliteConnection,
    input: &JobInput,
) -> Result<Option<JobView>, QueueError> {
    let query = input.validate()?;
    sqlx::query(
        "SELECT id, recording_id, title, state, error, confidence, coverage FROM local_lyrics_alignment
         WHERE recording_id = ? AND query = ? AND source_hash = ? AND audio_hash = ?",
    )
    .bind(input.recording_id.to_string())
    .bind(query)
    .bind(&input.source_hash)
    .bind(&input.audio_hash)
    .fetch_optional(db)
    .await?
    .as_ref()
    .map(view)
    .transpose()
}

pub(super) async fn enqueue(
    db: &mut SqliteConnection,
    input: &JobInput,
) -> Result<JobView, QueueError> {
    let query = input.validate()?;
    let recording = input.recording_id.to_string();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    if let Some(row) = sqlx::query(
        "SELECT id, recording_id, title, state, error, confidence, coverage
         FROM local_lyrics_alignment
         WHERE recording_id = ? AND query = ? AND source_hash = ? AND audio_hash = ?",
    )
    .bind(&recording)
    .bind(&query)
    .bind(&input.source_hash)
    .bind(&input.audio_hash)
    .fetch_optional(&mut *tx)
    .await?
    {
        let existing = view(&row)?;
        tx.commit().await?;
        return Ok(existing);
    }
    if active_count(&mut tx).await? >= MAX_ACTIVE {
        return Err(QueueError::Full);
    }
    // Retain at most 128 jobs/candidates. Prune least-recent terminal history
    // only, preferring discarded/failed work over useful derived timings.
    sqlx::query(
        "DELETE FROM local_lyrics_alignment WHERE rowid IN (
           SELECT rowid FROM local_lyrics_alignment
           WHERE state IN ('ready', 'failed', 'cancelled')
           ORDER BY (state = 'ready'), updated_at, rowid
           LIMIT (SELECT max(0, count(*) - ? + 1) FROM local_lyrics_alignment)
         )",
    )
    .bind(MAX_HISTORY)
    .execute(&mut *tx)
    .await?;
    let id = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO local_lyrics_alignment (id, recording_id, query, title, source_hash, audio_hash, state)
         VALUES (?, ?, ?, ?, ?, ?, 'queued')",
    )
    .bind(id.to_string())
    .bind(recording)
    .bind(query)
    .bind(&input.query.title)
    .bind(&input.source_hash)
    .bind(&input.audio_hash)
    .execute(&mut *tx)
    .await?;
    let result = get(&mut tx, id).await?;
    tx.commit().await?;
    Ok(result)
}

async fn active_count(db: &mut SqliteConnection) -> Result<i64, QueueError> {
    Ok(sqlx::query_scalar(
        "SELECT count(*) FROM local_lyrics_alignment WHERE state IN ('queued', 'running', 'paused')",
    )
    .fetch_one(db)
    .await?)
}

pub(super) async fn control(
    db: &mut SqliteConnection,
    id: Uuid,
    action: Action,
) -> Result<JobView, QueueError> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let current = get(&mut tx, id).await?;
    let next = match (action, current.state) {
        (Action::Pause, State::Queued | State::Running) => State::Paused,
        (Action::Resume, State::Paused) => State::Queued,
        (Action::Retry, State::Failed | State::Cancelled) => {
            if active_count(&mut tx).await? >= MAX_ACTIVE {
                return Err(QueueError::Full);
            }
            State::Queued
        }
        (Action::Cancel, State::Queued | State::Running | State::Paused) => State::Cancelled,
        _ => return Err(QueueError::InvalidState),
    };
    sqlx::query(
        "UPDATE local_lyrics_alignment SET state = ?, error = NULL, worker = NULL, claim_token = NULL,
         attempts = CASE WHEN ? THEN 0 WHEN ? THEN max(0, attempts - 1) ELSE attempts END,
         updated_at = unixepoch() WHERE id = ?",
    )
    .bind(next)
    .bind(matches!(action, Action::Retry))
    .bind(matches!(action, Action::Pause) && current.state == State::Running)
    .bind(id.to_string())
    .execute(&mut *tx)
    .await?;
    let updated = get(&mut tx, id).await?;
    tx.commit().await?;
    Ok(updated)
}

/// A distinct worker id may replace an abandoned run only when the
/// single-instance guard and process-wide mutex ensure that no previous
/// child is still running. Treat the returned token as a one-shot lease.
pub(super) async fn claim(
    db: &mut SqliteConnection,
    worker: Uuid,
) -> Result<Option<Claim>, QueueError> {
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await?;
    let worker = worker.to_string();
    sqlx::query(
        "UPDATE local_lyrics_alignment
         SET state = CASE WHEN attempts >= 3 THEN 'failed' ELSE 'queued' END,
             error = CASE WHEN attempts >= 3 THEN 'INTERRUPTED' ELSE NULL END,
             worker = NULL, claim_token = NULL, updated_at = unixepoch()
         WHERE state = 'running' AND worker <> ?",
    )
    .bind(&worker)
    .execute(&mut *tx)
    .await?;
    let token = Uuid::new_v4().to_string();
    let row = sqlx::query(
        "UPDATE local_lyrics_alignment
         SET state = 'running', worker = ?, claim_token = ?, attempts = attempts + 1, updated_at = unixepoch()
         WHERE rowid = (
             SELECT rowid FROM local_lyrics_alignment
             WHERE state = 'queued' AND attempts < 3
                AND NOT EXISTS (SELECT 1 FROM local_lyrics_alignment WHERE state = 'running')
             ORDER BY created_at, rowid LIMIT 1
         ) RETURNING id, recording_id, query, source_hash, audio_hash",
    )
    .bind(worker)
    .bind(&token)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    let input = JobInput {
        recording_id: Uuid::parse_str(row.try_get("recording_id")?)
            .map_err(|_| QueueError::StorageUnavailable)?,
        query: serde_json::from_str(row.try_get("query")?)
            .map_err(|_| QueueError::StorageUnavailable)?,
        source_hash: row.try_get("source_hash")?,
        audio_hash: row.try_get("audio_hash")?,
    };
    let id = Uuid::parse_str(row.try_get("id")?).map_err(|_| QueueError::StorageUnavailable)?;
    tx.commit().await?;
    Ok(Some(Claim { id, input, token }))
}

pub(super) async fn active(db: &mut SqliteConnection, claim: &Claim) -> Result<bool, QueueError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM local_lyrics_alignment WHERE id = ? AND state = 'running' AND claim_token = ?)",
    )
    .bind(claim.id.to_string())
    .bind(&claim.token)
    .fetch_one(db)
    .await?)
}

/// Returns false for a stale worker (paused, cancelled, or replaced).
/// Malformed geometry never becomes a selectable version.
pub(super) async fn finish(
    db: &mut SqliteConnection,
    claim: &Claim,
    result: Result<&Aligned, Failure>,
) -> Result<bool, QueueError> {
    let encoded = result.and_then(|candidate| candidate.checked_json());
    let (state, error, result, coverage, confidence) = match (encoded, result) {
        (Ok(json), Ok(value)) => (
            State::Ready,
            None,
            Some(json),
            Some(value.coverage),
            Some(value.confidence),
        ),
        (Err(error), _) => (State::Failed, Some(error), None, None, None),
        (Ok(_), Err(_)) => return Err(QueueError::StorageUnavailable),
    };
    let update = sqlx::query(
        "UPDATE local_lyrics_alignment
         SET state = ?, error = ?, result = ?, coverage = ?, confidence = ?,
             worker = NULL, claim_token = NULL, updated_at = unixepoch()
         WHERE id = ? AND state = 'running' AND claim_token = ?",
    )
    .bind(state)
    .bind(error)
    .bind(result)
    .bind(coverage)
    .bind(confidence)
    .bind(claim.id.to_string())
    .bind(&claim.token)
    .execute(db)
    .await?;
    Ok(update.rows_affected() == 1)
}

pub(super) async fn candidate(
    db: &mut SqliteConnection,
    input: &JobInput,
) -> Result<Option<Aligned>, QueueError> {
    let query = input.validate()?;
    let json = sqlx::query_scalar::<_, String>(
        "SELECT result FROM local_lyrics_alignment WHERE state = 'ready'
         AND recording_id = ? AND query = ? AND source_hash = ? AND audio_hash = ?",
    )
    .bind(input.recording_id.to_string())
    .bind(query)
    .bind(&input.source_hash)
    .bind(&input.audio_hash)
    .fetch_optional(db)
    .await?;
    json.map(|json| {
        let decoded: Aligned =
            serde_json::from_str(&json).map_err(|_| QueueError::StorageUnavailable)?;
        decoded
            .validate()
            .map_err(|_| QueueError::StorageUnavailable)?;
        Ok(decoded)
    })
    .transpose()
}

#[cfg(test)]
mod tests;

//! Durable negative results and retry deadlines; never equate transport errors with absence.
use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{LyricsError, LyricsQuery};

const MONTH_MS: i64 = 30 * 24 * 60 * 60 * 1000;

pub(super) struct Check {
    pub status: String,
    pub next_attempt_at: i64,
    pub failures: i64,
}

pub(super) fn now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .ok()
        .and_then(|duration| duration.as_millis().try_into().ok())
        .unwrap_or(0)
}

pub(super) async fn read(
    db: &mut SqliteConnection,
    recording: Uuid,
    provider: &str,
    query: &LyricsQuery,
) -> Option<Check> {
    let query = serde_json::to_string(query).ok()?;
    let (status, next_attempt_at, failures) = sqlx::query_as::<_, (String, i64, i64)>(
        "SELECT status, next_attempt_at, failures FROM lyrics_checks
         WHERE recording_id=? AND provider=? AND (query=? OR
           (status='missing' AND next_attempt_at=9223372036854775807))",
    )
    .bind(recording.to_string())
    .bind(provider)
    .bind(query)
    .fetch_optional(db)
    .await
    .ok()??;
    Some(Check {
        status,
        next_attempt_at,
        failures,
    })
}

pub(super) async fn save(
    db: &mut SqliteConnection,
    recording: Uuid,
    provider: &str,
    query: &LyricsQuery,
    status: &str,
    previous: Option<&Check>,
) {
    if save_with_reason(db, recording, provider, query, status, previous, None)
        .await
        .is_err()
    {
        eprintln!("Lyrics: lookup state write failed");
    }
}

pub(super) async fn save_with_reason(
    db: &mut SqliteConnection,
    recording: Uuid,
    provider: &str,
    query: &LyricsQuery,
    status: &str,
    previous: Option<&Check>,
    reason: Option<&str>,
) -> Result<(), LyricsError> {
    let query = serde_json::to_string(query).map_err(|_| LyricsError::LyricsUnavailable)?;
    if query.len() > 4096 {
        return Err(LyricsError::LyricsUnavailable);
    }
    let failures = if status == "retry" {
        previous
            .map_or(1, |check| check.failures.saturating_add(1))
            .min(16)
    } else {
        0
    };
    let delay = if status == "retry" {
        (60_000_i64 << (failures - 1).min(6)).min(3_600_000)
    } else {
        MONTH_MS
    };
    let checked_at = now();
    sqlx::query(
        "INSERT INTO lyrics_checks(recording_id,provider,query,status,next_attempt_at,failures,last_error,checked_at)
         VALUES (?,?,?,?,?,?,?,?) ON CONFLICT(recording_id,provider) DO UPDATE SET
         query=excluded.query,status=excluded.status,next_attempt_at=excluded.next_attempt_at,
         failures=excluded.failures,last_error=excluded.last_error,checked_at=excluded.checked_at",
    )
    .bind(recording.to_string())
    .bind(provider)
    .bind(query)
    .bind(status)
    .bind(checked_at.saturating_add(delay))
    .bind(failures)
    .bind(reason)
    .bind(checked_at)
    .execute(db)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    Ok(())
}

/// Explicit user choice, never inferred from a failed provider response.
/// The sentinel is independent of query spelling and survives restarts.
pub(super) async fn mark_missing(
    db: &mut SqliteConnection,
    recording: Uuid,
) -> Result<(), LyricsError> {
    let result = sqlx::query(
        "UPDATE lyrics_checks SET status='missing', next_attempt_at=9223372036854775807,
         failures=0, last_error=NULL, checked_at=?
         WHERE recording_id=? AND provider='lrclib'
         AND (status='retry' OR (status='missing' AND next_attempt_at=9223372036854775807))
         AND EXISTS(SELECT 1 FROM managed_audio a WHERE a.recording_id=lyrics_checks.recording_id)
         AND NOT EXISTS(SELECT 1 FROM text_cache c WHERE c.recording_id=lyrics_checks.recording_id
            AND c.provider='lrclib' AND c.version='2' AND c.locale='und'
            AND (c.expires_at IS NULL OR c.expires_at > ?) AND json_valid(c.payload))",
    )
    .bind(now())
    .bind(recording.to_string())
    .bind(now())
    .execute(db)
    .await
    .map_err(|_| LyricsError::LyricsUnavailable)?;
    if result.rows_affected() == 0 {
        return Err(LyricsError::LyricsUnavailable);
    }
    Ok(())
}

impl Check {
    pub(super) fn manually_missing(&self) -> bool {
        self.status == "missing" && self.next_attempt_at == i64::MAX
    }

    pub(super) fn error(&self) -> LyricsError {
        if self.status == "missing" {
            LyricsError::LyricsNotFound
        } else {
            LyricsError::LyricsUnavailable
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use sqlx::Connection;

    #[test]
    fn response_retry_migration_requeues_only_incompatible_lrclib_responses() {
        tauri::async_runtime::block_on(async {
            let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
            sqlx::raw_sql(include_str!("../../migrations/0047_lyrics_checks.sql"))
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::raw_sql(include_str!(
                "../../migrations/0055_lyrics_retry_diagnostics.sql"
            ))
            .execute(&mut db)
            .await
            .unwrap();
            sqlx::raw_sql(
                "INSERT INTO lyrics_checks(recording_id,provider,query,status,next_attempt_at,failures,last_error,checked_at) VALUES
                ('parse','lrclib','{}','retry',100,16,'response',10),
                ('size','lrclib','{}','retry',100,16,'response_size',10),
                ('manual','lrclib','{}','missing',9223372036854775807,0,NULL,10),
                ('missing','lrclib','{}','missing',100,0,NULL,10),
                ('network','lrclib','{}','retry',100,5,'network',10),
                ('plain','lrclib','{}','plain',100,0,NULL,10),
                ('other','other','{}','retry',100,16,'response',10);"
            ).execute(&mut db).await.unwrap();
            sqlx::raw_sql(include_str!(
                "../../migrations/0084_lrclib_response_retry.sql"
            ))
            .execute(&mut db)
            .await
            .unwrap();
            let remaining: Vec<String> =
                sqlx::query_scalar("SELECT recording_id FROM lyrics_checks ORDER BY recording_id")
                    .fetch_all(&mut db)
                    .await
                    .unwrap();
            assert_eq!(
                remaining,
                ["manual", "missing", "network", "other", "plain"]
            );
        });
    }

    #[test]
    fn absence_is_persistent_but_metadata_changes_invalidate_it() {
        tauri::async_runtime::block_on(async {
            let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
            sqlx::raw_sql(include_str!("../../migrations/0047_lyrics_checks.sql"))
                .execute(&mut db)
                .await
                .unwrap();
            sqlx::raw_sql(include_str!(
                "../../migrations/0055_lyrics_retry_diagnostics.sql"
            ))
            .execute(&mut db)
            .await
            .unwrap();
            let id = Uuid::new_v4();
            let mut query = LyricsQuery {
                title: "fixture".into(),
                artist: "artist".into(),
                album: None,
                duration_ms: Some(180_000),
                external_id: None,
                version_kind: None,
            };
            save(&mut db, id, "lrclib", &query, "missing", None).await;
            let check = read(&mut db, id, "lrclib", &query).await.unwrap();
            assert_eq!(check.error(), LyricsError::LyricsNotFound);
            assert!(check.next_attempt_at > now() + MONTH_MS - 1000);
            query.title = "corrected".into();
            assert!(read(&mut db, id, "lrclib", &query).await.is_none());
            save_with_reason(
                &mut db,
                id,
                "lrclib",
                &query,
                "retry",
                None,
                Some("network"),
            )
            .await
            .unwrap();
            let diagnostic: (String, i64) = sqlx::query_as(
                "SELECT last_error, checked_at FROM lyrics_checks WHERE recording_id=?",
            )
            .bind(id.to_string())
            .fetch_one(&mut db)
            .await
            .unwrap();
            assert_eq!(diagnostic.0, "network");
            assert!(diagnostic.1 > 0);
            let retry = read(&mut db, id, "lrclib", &query).await.unwrap();
            assert_eq!(retry.error(), LyricsError::LyricsUnavailable);
            assert_eq!(retry.failures, 1);
            assert!(retry.next_attempt_at <= now() + 60_000);
            sqlx::raw_sql(
                "CREATE TABLE managed_audio(recording_id TEXT);
                 CREATE TABLE text_cache(recording_id TEXT, provider TEXT, version TEXT,
                    locale TEXT, expires_at INTEGER, payload TEXT);",
            )
            .execute(&mut db)
            .await
            .unwrap();
            assert!(mark_missing(&mut db, id).await.is_err());
            sqlx::query("INSERT INTO managed_audio VALUES (?)")
                .bind(id.to_string())
                .execute(&mut db)
                .await
                .unwrap();
            mark_missing(&mut db, id).await.unwrap();
            mark_missing(&mut db, id).await.unwrap();
            query.title = "different playback title".into();
            let manual = read(&mut db, id, "lrclib", &query).await.unwrap();
            assert!(manual.manually_missing());
            assert_eq!(manual.error(), LyricsError::LyricsNotFound);
            sqlx::query("UPDATE lyrics_checks SET next_attempt_at=0 WHERE recording_id=?")
                .bind(id.to_string())
                .execute(&mut db)
                .await
                .unwrap();
            assert!(read(&mut db, id, "lrclib", &query).await.is_none());
        });
    }
}

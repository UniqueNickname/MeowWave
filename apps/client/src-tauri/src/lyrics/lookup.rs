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
         WHERE recording_id=? AND provider=? AND query=?",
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
    let Ok(query) = serde_json::to_string(query) else {
        return;
    };
    if query.len() > 4096 {
        return;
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
    if sqlx::query(
        "INSERT INTO lyrics_checks(recording_id,provider,query,status,next_attempt_at,failures)
         VALUES (?,?,?,?,?,?) ON CONFLICT(recording_id,provider) DO UPDATE SET
         query=excluded.query,status=excluded.status,next_attempt_at=excluded.next_attempt_at,
         failures=excluded.failures",
    )
    .bind(recording.to_string())
    .bind(provider)
    .bind(query)
    .bind(status)
    .bind(now().saturating_add(delay))
    .bind(failures)
    .execute(db)
    .await
    .is_err()
    {
        eprintln!("Lyrics: lookup state write failed");
    }
}

impl Check {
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
    fn absence_is_persistent_but_metadata_changes_invalidate_it() {
        tauri::async_runtime::block_on(async {
            let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
            sqlx::raw_sql(include_str!("../../migrations/0047_lyrics_checks.sql"))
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
            save(&mut db, id, "lrclib", &query, "retry", None).await;
            let retry = read(&mut db, id, "lrclib", &query).await.unwrap();
            assert_eq!(retry.error(), LyricsError::LyricsUnavailable);
            assert_eq!(retry.failures, 1);
            assert!(retry.next_attempt_at <= now() + 60_000);
        });
    }
}

//! Poll the user's own job status in bounded batches. Source-waiting local
//! intents do not open a transfer slot or submit repeated acquisition requests.
use super::*;
use crate::library::catalog::storage::{download_statuses, ImprovementJob};
use std::time::{Duration, Instant};

const BATCH: i64 = 256;
const PARKED: &str = "DOWNLOAD_WAITING_FOR_SOURCE";

pub(crate) fn server_replaced_error(error: &str, status: &ImprovementJob) -> bool {
    let cancelled = matches!(
        error,
        "DOWNLOAD_OWNER_CANCELED"
            | "DOWNLOAD_STORAGE_CANCELED"
            | "DOWNLOAD_SOURCE_SUPERSEDED"
            | "DOWNLOAD_INTENT_INACTIVE"
    );
    match status.status.as_str() {
        "retry" => cancelled,
        "queued" | "running" | "completed" => {
            cancelled
                || matches!(
                    error,
                    PARKED
                        | "DOWNLOAD_STORAGE_WAITING"
                        | "EXTERNAL_SOURCE_MISSING"
                        | "EXTERNAL_AUDIO_UNAVAILABLE"
                        | "MONOCHROME_AUTH_REQUIRED"
                        | "EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED"
                )
        }
        _ => false,
    }
}

#[derive(Default)]
pub(crate) struct Cursor {
    owner: Option<ProfileScope>,
    after: String,
    next: Option<Instant>,
}

impl Cursor {
    pub(crate) fn has_more(&self) -> bool {
        !self.after.is_empty()
    }
}

#[derive(sqlx::FromRow)]
struct Row {
    key: String,
    recording: String,
    op: String,
    error: Option<String>,
}

async fn rows(
    db: &mut SqliteConnection,
    device: Uuid,
    after: &str,
) -> Result<Vec<Row>, sqlx::Error> {
    sqlx::query_as(
        "WITH candidates AS (
           SELECT 'd:'||d.recording_id AS key,d.recording_id AS recording,d.sync_op_id AS op,d.error
           FROM storage_discovery_downloads d WHERE d.device_id=?1
           UNION ALL
           SELECT 'a:'||i.recording_id,i.recording_id,
               (SELECT s.op_id FROM storage_audio_sync_sent s
                LEFT JOIN storage_audio_sync_policy p ON p.device_id=s.device_id
                WHERE s.device_id=?1 AND s.recording_id=i.recording_id AND s.op_id IS NOT NULL
                  AND (s.generation=0 OR (s.generation=p.generation AND p.enabled=1))
                ORDER BY s.generation=0 DESC LIMIT 1),i.download_error
           FROM auto_download_intents i
           WHERE i.device_id=?1 AND i.suppressed=0
             AND NOT EXISTS(SELECT 1 FROM storage_discovery_downloads d WHERE d.device_id=?1 AND d.recording_id=i.recording_id)
             AND (i.download_error IS NOT NULL OR NOT EXISTS(SELECT 1 FROM managed_audio m WHERE m.recording_id=i.recording_id))
         )
         SELECT key,recording,op,error FROM candidates
         WHERE key>?2 AND op IS NOT NULL ORDER BY key LIMIT ?3",
    )
    .bind(device.to_string()).bind(after).bind(BATCH)
    .fetch_all(db).await
}

fn next_error(error: Option<&str>, status: &ImprovementJob) -> Option<Option<&'static str>> {
    if status.status == "retry" && status.error_code.as_deref() == Some("WAITING_FOR_SOURCE") {
        return (error != Some(PARKED)).then_some(Some(PARKED));
    }
    // A parked local intent resumes only once Storage can actually serve it,
    // or when a new terminal failure needs to be surfaced to the user.
    if error == Some(PARKED) {
        return matches!(status.status.as_str(), "completed" | "failed" | "cancelled")
            .then_some(None);
    }
    if error.is_some_and(|code| server_replaced_error(code, status)) {
        return Some(None);
    }
    None
}

pub(crate) async fn step(auth: &AuthClient, cursor: &mut Cursor) -> Result<bool, AudioError> {
    let scope = crate::library::local_profile::profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    if cursor.owner.as_ref() != Some(&scope) {
        *cursor = Cursor {
            owner: Some(scope.clone()),
            ..Cursor::default()
        };
    }
    if cursor.next.is_some_and(|next| Instant::now() < next) {
        return Ok(false);
    }
    let candidates = {
        let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
        if profile.device != scope.device {
            return Err(AudioError::AudioProfileUnavailable);
        }
        rows(&mut profile.database, scope.device, &cursor.after)
            .await
            .map_err(storage_error)?
    };
    let ids = candidates
        .iter()
        .map(|row| row.op.clone())
        .collect::<Vec<_>>();
    let statuses = if ids.is_empty() {
        Default::default()
    } else {
        download_statuses(auth, &scope, &ids).await?
    };
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
    if profile.device != scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let mut changed = false;
    for row in &candidates {
        let Some(status) = statuses.get(&row.op) else {
            continue;
        };
        let Some(error) = next_error(row.error.as_deref(), status) else {
            continue;
        };
        // Fence the returned status by the original sync operation and the
        // observed error; a newer request can never inherit a stale park.
        let updated = if row.key.starts_with("d:") {
            sqlx::query(
                "UPDATE storage_discovery_downloads SET error=?,next_attempt_at=0
                         WHERE device_id=? AND recording_id=? AND sync_op_id=? AND error IS ?",
            )
            .bind(error)
            .bind(scope.device.to_string())
            .bind(&row.recording)
            .bind(&row.op)
            .bind(&row.error)
            .execute(&mut profile.database)
            .await
            .map_err(storage_error)?
        } else {
            sqlx::query("UPDATE auto_download_intents AS i SET download_error=?,next_attempt_at=0
                         WHERE device_id=? AND recording_id=? AND download_error IS ? AND suppressed=0
                         AND ?=(SELECT s.op_id FROM storage_audio_sync_sent s
                           LEFT JOIN storage_audio_sync_policy p ON p.device_id=s.device_id
                           WHERE s.device_id=i.device_id AND s.recording_id=i.recording_id AND s.op_id IS NOT NULL
                             AND (s.generation=0 OR (s.generation=p.generation AND p.enabled=1))
                           ORDER BY s.generation=0 DESC LIMIT 1)")
                .bind(error).bind(scope.device.to_string()).bind(&row.recording).bind(&row.error).bind(&row.op)
                .execute(&mut profile.database).await.map_err(storage_error)?
        };
        changed |= updated.rows_affected() != 0;
    }
    if let Some(last) = candidates.last() {
        cursor.after.clone_from(&last.key);
    }
    if (candidates.len() as i64) < BATCH {
        cursor.after.clear();
        cursor.next = Some(Instant::now() + Duration::from_secs(30));
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn status(status: &str, code: Option<&str>) -> ImprovementJob {
        ImprovementJob {
            status: status.into(),
            error_code: code.map(str::to_owned),
            provider: None,
            stage: None,
            bytes: None,
        }
    }
    #[tokio::test]
    async fn large_queue_is_polled_in_bounded_scoped_batches() {
        let root = tempfile::tempdir().unwrap();
        let mut db = crate::library::profile_db::open_database(&root.path().join("sync.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let other = Uuid::new_v4();
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        for current in std::iter::repeat_n(device, 368).chain(std::iter::once(other)) {
            sqlx::query("INSERT INTO storage_discovery_downloads(device_id,recording_id,operation_id,sync_op_id,title) VALUES(?,?,?,?,'Fixture')")
                .bind(current.to_string()).bind(Uuid::new_v4().to_string()).bind(Uuid::new_v4().to_string())
                .bind(Uuid::new_v4().to_string()).execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
        let first = rows(&mut db, device, "").await.unwrap();
        assert_eq!(first.len(), 256);
        let last = &first.last().unwrap().key;
        let second = rows(&mut db, device, last).await.unwrap();
        assert_eq!(second.len(), 112);
        assert!(rows(&mut db, device, &second.last().unwrap().key)
            .await
            .unwrap()
            .is_empty());
    }
    #[test]
    fn server_cancellation_waits_for_a_replacement_job() {
        for error in [
            AudioError::DownloadOwnerCanceled,
            AudioError::DownloadStorageCanceled,
            AudioError::DownloadSourceSuperseded,
            AudioError::DownloadIntentInactive,
        ] {
            let code = crate::downloads::error_code(&error);
            assert_eq!(next_error(Some(&code), &status("cancelled", None)), None);
            assert_eq!(
                next_error(Some(&code), &status("retry", Some("NETWORK"))),
                Some(None)
            );
            assert_eq!(next_error(Some(&code), &status("queued", None)), Some(None));
        }
    }

    #[test]
    fn park_once_and_resume_only_on_ready_or_terminal_result() {
        assert_eq!(
            next_error(None, &status("retry", Some("WAITING_FOR_SOURCE"))),
            Some(Some(PARKED))
        );
        assert_eq!(
            next_error(Some(PARKED), &status("retry", Some("WAITING_FOR_SOURCE"))),
            None
        );
        assert_eq!(next_error(Some(PARKED), &status("running", None)), None);
        assert_eq!(
            next_error(Some(PARKED), &status("completed", None)),
            Some(None)
        );
        assert_eq!(
            next_error(Some("EXTERNAL_SOURCE_MISSING"), &status("running", None)),
            Some(None)
        );
        assert_eq!(
            next_error(
                Some("AUDIO_LINK_STORAGE_UNAVAILABLE"),
                &status("completed", None)
            ),
            None
        );
    }
}

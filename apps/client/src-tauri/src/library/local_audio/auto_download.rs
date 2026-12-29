//! Durable profile/device-local reconciliation of active likes and managed audio.
use std::{os::windows::ffi::OsStrExt, path::Path};

use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;
use windows_sys::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;

use super::{AudioError, AuthClient, LocalAudioProfile};
use crate::library::local_profile::ProfileScope;

mod cancel_all;
mod manual;
mod playlists;
mod policy;
pub(crate) mod storage_discovery;
pub(crate) mod waiting;
pub(crate) use cancel_all::cancel_all;
pub(crate) use manual::{discard, finish_manual, next_manual, queue, retry};
pub(crate) use playlists::{playlist_enabled, set_playlist_enabled};
pub(crate) use policy::{cleanup_enabled, read, write};

pub(crate) struct Candidate {
    pub(crate) scope: ProfileScope,
    pub(crate) recording: Uuid,
    pub(crate) discovery_id: Option<String>,
    pub(crate) youtube_id: Option<String>,
    pub(crate) ignore_duration: bool,
    pub(crate) storage_operation: Option<String>,
}

fn storage_error(_: sqlx::Error) -> AudioError {
    AudioError::AudioLinkStorageUnavailable
}

pub(crate) fn free_bytes(path: &Path) -> Option<u64> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut free = 0;
    let ok = unsafe {
        GetDiskFreeSpaceExW(
            wide.as_ptr(),
            &mut free,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(free)
}

async fn reconcile(db: &mut SqliteConnection, device: Uuid) -> Result<(), AudioError> {
    let device = device.to_string();
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    sqlx::query("INSERT OR IGNORE INTO auto_download_policy (device_id) VALUES (?)")
        .bind(&device)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    sqlx::query(
        "DELETE FROM auto_download_intents WHERE device_id = ?
         AND recording_id NOT IN (SELECT recording_id FROM auto_download_likes)
         AND recording_id NOT IN (SELECT recording_id FROM playlist_download_tracks WHERE device_id = ?1)",
    )
    .bind(&device)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    sqlx::query(
        "INSERT OR IGNORE INTO auto_download_intents (device_id, recording_id)
         SELECT ?1, recording_id FROM auto_download_likes
         UNION SELECT ?1, recording_id FROM playlist_download_tracks WHERE device_id = ?1",
    )
    .bind(&device)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)
}

impl LocalAudioProfile<'_> {
    pub(crate) async fn auto_download_allowed(
        &mut self,
        recording: Uuid,
    ) -> Result<bool, AudioError> {
        Ok(self.auto_download_capacity(recording, 2).await? > 0)
    }

    pub(crate) async fn auto_download_capacity(
        &mut self,
        recording: Uuid,
        copies: u64,
    ) -> Result<u64, AudioError> {
        self.capacity(recording, copies, false).await
    }

    pub(crate) async fn replacement_capacity(
        &mut self,
        recording: Uuid,
    ) -> Result<u64, AudioError> {
        self.capacity(recording, 2, true).await
    }

    async fn capacity(
        &mut self,
        recording: Uuid,
        copies: u64,
        replacement: bool,
    ) -> Result<u64, AudioError> {
        let policy: Option<(i64, i64, i64)> = sqlx::query_as(
            "SELECT max_managed_bytes, reserve_free_bytes,
                    (SELECT coalesce(sum(size_bytes), 0) FROM (SELECT max(size_bytes) AS size_bytes FROM managed_audio WHERE NOT (?3 AND recording_id=?2) GROUP BY sha256))
             FROM auto_download_policy WHERE device_id = ?1
             AND (?3 OR (enabled = 1 AND EXISTS (SELECT 1 FROM auto_download_likes WHERE recording_id = ?2))
                  OR EXISTS (SELECT 1 FROM playlist_download_tracks WHERE device_id = ?1 AND recording_id = ?2))
             AND NOT EXISTS (SELECT 1 FROM auto_download_intents
                WHERE device_id = ?1 AND recording_id = ?2 AND suppressed = 1)",
        )
        .bind(self.device.to_string())
        .bind(recording.to_string())
        .bind(replacement)
        .fetch_optional(&mut self.database)
        .await
        .map_err(storage_error)?;
        let Some((budget, reserve, used)) = policy else {
            return Ok(0);
        };
        let directory = self.managed_directory()?;
        if std::fs::create_dir_all(&directory).is_err() {
            return Ok(0);
        }
        let remaining = budget.saturating_sub(used).max(0) as u64;
        let disk = free_bytes(&directory)
            .unwrap_or(0)
            .saturating_sub(reserve as u64)
            / copies.max(1);
        Ok(remaining.min(disk))
    }
}

pub(crate) async fn next(auth: &AuthClient) -> Result<Option<Candidate>, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    reconcile(&mut profile.database, profile.device).await?;
    let id: Option<String> = sqlx::query_scalar(
        "SELECT i.recording_id FROM auto_download_intents i
         JOIN auto_download_policy p ON p.device_id = i.device_id
         WHERE i.device_id = ? AND i.suppressed = 0
         AND ((p.enabled = 1 AND EXISTS (SELECT 1 FROM auto_download_likes l WHERE l.recording_id = i.recording_id))
              OR EXISTS (SELECT 1 FROM playlist_download_tracks t WHERE t.device_id = i.device_id AND t.recording_id = i.recording_id))
         AND i.next_attempt_at <= unixepoch()
         AND (i.download_error IS NULL OR i.download_error='DOWNLOAD_BUSY')
         AND NOT EXISTS (SELECT 1 FROM storage_discovery_downloads d WHERE d.device_id=i.device_id AND d.recording_id=i.recording_id)
         AND NOT EXISTS (SELECT 1 FROM provider_observations o WHERE o.device_id=i.device_id
              AND o.recording_id=i.recording_id AND o.download_requested=1)
         AND NOT EXISTS (SELECT 1 FROM local_file_queue f WHERE f.device_id=i.device_id
              AND f.recording_id=i.recording_id)
         ORDER BY i.next_attempt_at, i.recording_id LIMIT 1",
    )
    .bind(profile.device.to_string())
    .fetch_optional(&mut profile.database)
    .await
    .map_err(storage_error)?;
    let Some(id) = id else {
        return Ok(None);
    };
    let recording = Uuid::parse_str(&id).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let ready = profile.verified_managed(recording).await?.is_some();
    if ready || !profile.auto_download_allowed(recording).await? {
        let delay = if ready { 86400 } else { 300 };
        postpone(&mut profile, recording, delay, false, None).await?;
        return Ok(None);
    }
    sqlx::query(
        "UPDATE auto_download_intents SET download_error=NULL
         WHERE device_id=? AND recording_id=?",
    )
    .bind(profile.device.to_string())
    .bind(recording.to_string())
    .execute(&mut profile.database)
    .await
    .map_err(storage_error)?;
    let storage_operation = sqlx::query_scalar(
        "SELECT s.op_id FROM storage_audio_sync_sent s
         LEFT JOIN storage_audio_sync_policy p ON p.device_id=s.device_id
         WHERE s.device_id=? AND s.recording_id=? AND s.op_id IS NOT NULL
           AND (s.generation=0 OR (s.generation=p.generation AND p.enabled=1))
         ORDER BY s.generation=0 DESC LIMIT 1",
    )
    .bind(profile.device.to_string())
    .bind(recording.to_string())
    .fetch_optional(&mut profile.database)
    .await
    .map_err(storage_error)?;
    Ok(Some(Candidate {
        scope: ProfileScope {
            path: profile.path.clone(),
            device: profile.device,
        },
        recording,
        discovery_id: None,
        youtube_id: None,
        ignore_duration: false,
        storage_operation,
    }))
}

async fn postpone(
    profile: &mut LocalAudioProfile<'_>,
    recording: Uuid,
    delay: i64,
    suppressed: bool,
    error: Option<String>,
) -> Result<(), AudioError> {
    sqlx::query(
        "UPDATE auto_download_intents SET next_attempt_at = unixepoch() + ?, suppressed = max(suppressed, ?), download_error = ?
         WHERE device_id = ? AND recording_id = ?",
    )
    .bind(delay)
    .bind(suppressed)
    .bind(error)
    .bind(profile.device.to_string())
    .bind(recording.to_string())
    .execute(&mut profile.database)
    .await
    .map_err(storage_error)?;
    Ok(())
}

pub(crate) async fn finish(
    auth: &AuthClient,
    candidate: &Candidate,
    result: &Result<(), AudioError>,
) -> Result<(), AudioError> {
    let mut profile = LocalAudioProfile::open(auth, Some(&candidate.scope.path)).await?;
    if profile.device != candidate.scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    let delay = match result {
        Ok(()) => 86400,
        Err(AudioError::DownloadBusy | AudioError::DownloadStorageWaiting) => 15,
        Err(_) => 300,
    };
    postpone(
        &mut profile,
        candidate.recording,
        delay,
        matches!(result, Err(AudioError::DownloadCanceled)),
        result
            .as_ref()
            .err()
            .filter(|error| {
                !matches!(
                    **error,
                    AudioError::DownloadBusy | AudioError::DownloadStorageWaiting
                )
            })
            .map(crate::downloads::error_code),
    )
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;

    #[test]
    fn intents_are_durable_idempotent_and_follow_redirects() {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("library.sqlite");
            let mut db = open_database(&path).await.unwrap();
            let (device, other, old, canonical) = (
                Uuid::new_v4(),
                Uuid::new_v4(),
                Uuid::new_v4(),
                Uuid::new_v4(),
            );
            sqlx::query(
                "INSERT INTO sync_state (scope,cursor,written_at,include_likes)
                 VALUES ('library','test',0,1)",
            )
            .execute(&mut db)
            .await
            .unwrap();
            for (kind, id, payload) in [
                ("recording", canonical, serde_json::json!({})),
                (
                    "recording_redirect",
                    old,
                    serde_json::json!({"recording_id":canonical}),
                ),
                ("like", old, serde_json::json!({"active":true})),
            ] {
                sqlx::query("INSERT INTO cached_entities VALUES (?,?,1,?)")
                    .bind(kind)
                    .bind(id.to_string())
                    .bind(payload.to_string())
                    .execute(&mut db)
                    .await
                    .unwrap();
            }
            reconcile(&mut db, device).await.unwrap();
            db.close().await.unwrap();
            let mut db = open_database(&path).await.unwrap();
            reconcile(&mut db, device).await.unwrap();
            reconcile(&mut db, other).await.unwrap();
            let rows: Vec<(String, String)> =
                sqlx::query_as("SELECT device_id, recording_id FROM auto_download_intents")
                    .fetch_all(&mut db)
                    .await
                    .unwrap();
            assert_eq!(rows.len(), 2);
            let foreign_path = root.path().join("foreign.sqlite");
            let mut foreign = open_database(&foreign_path).await.unwrap();
            reconcile(&mut foreign, Uuid::new_v4()).await.unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM auto_download_intents")
                    .fetch_one(&mut foreign)
                    .await
                    .unwrap(),
                0
            );
            assert!(rows.iter().all(|row| row.1 == canonical.to_string()));
            sqlx::query(
                "UPDATE cached_entities SET payload = '{\"active\":false}' WHERE kind = 'like'",
            )
            .execute(&mut db)
            .await
            .unwrap();
            reconcile(&mut db, device).await.unwrap();
            let remaining: Vec<String> =
                sqlx::query_scalar("SELECT device_id FROM auto_download_intents")
                    .fetch_all(&mut db)
                    .await
                    .unwrap();
            assert_eq!(remaining, [other.to_string()]);
        });
    }
}

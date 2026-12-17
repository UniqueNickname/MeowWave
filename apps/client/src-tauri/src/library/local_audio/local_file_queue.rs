//! Durable, profile-local file selections. Only the download worker opens audio.
use std::path::Path;

use sqlx::{Connection, SqliteConnection};
use uuid::Uuid;

use super::{AudioError, AuthClient, LocalAudioProfile};
use crate::{downloads::local_file::FileImportRequest, library::local_profile::ProfileScope};

#[derive(sqlx::FromRow)]
pub(crate) struct Selection {
    pub(crate) operation_id: String,
    pub(crate) recording_id: Option<String>,
    pub(crate) discovery_id: Option<String>,
    pub(crate) source_path: String,
    pub(crate) review_mode: Option<String>,
    pub(crate) source_kind: String,
}

fn storage_error(_: sqlx::Error) -> AudioError {
    AudioError::AudioLinkStorageUnavailable
}

async fn scoped<'a>(
    auth: &'a AuthClient,
    scope: &ProfileScope,
) -> Result<LocalAudioProfile<'a>, AudioError> {
    let profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
    if profile.device != scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    Ok(profile)
}

pub(crate) async fn enqueue(
    auth: &AuthClient,
    scope: &ProfileScope,
    request: FileImportRequest,
    path: &Path,
) -> Result<String, AudioError> {
    let source = path.to_str().ok_or(AudioError::AudioFormatUnsupported)?;
    validate_target(&request)?;
    let mut profile = scoped(auth, scope).await?;
    insert(&mut profile.database, scope.device, request, source, None).await
}

pub(crate) async fn enqueue_browser_capture(
    auth: &AuthClient,
    scope: &ProfileScope,
    request: FileImportRequest,
    path: &Path,
) -> Result<(String, bool), AudioError> {
    validate_target(&request)?;
    let source = path.to_str().ok_or(AudioError::AudioFormatUnsupported)?;
    let mut profile = scoped(auth, scope).await?;
    let operation = insert(&mut profile.database, scope.device, request, source, None).await?;
    let selected: Option<String> = sqlx::query_scalar(
        "SELECT source_path FROM local_file_queue WHERE operation_id=? AND device_id=?",
    )
    .bind(&operation)
    .bind(scope.device.to_string())
    .fetch_optional(&mut profile.database)
    .await
    .map_err(storage_error)?;
    Ok((operation, selected.as_deref() == Some(source)))
}

/// Only clean the app's captured single-file directory, never a picked user's file.
pub(super) fn clean_browser_capture(scope: &ProfileScope, original: &str) {
    use std::os::windows::fs::MetadataExt;
    let path = Path::new(original);
    let Some(parent) = path.parent() else { return };
    let Some(root) = scope
        .path
        .parent()
        .map(|p| p.join(format!("browser-audio-{}", scope.device)))
    else {
        return;
    };
    if parent.parent() != Some(root.as_path())
        || !parent
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| {
                n.strip_prefix("session-")
                    .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_alphanumeric()))
            })
        || path.file_name().and_then(|n| n.to_str()) != Some("track.mp3")
        || [&root as &Path, parent].into_iter().any(|p| {
            std::fs::symlink_metadata(p)
                .map_or(true, |m| !m.is_dir() || m.file_attributes() & 0x400 != 0)
        })
    {
        return;
    }
    let _ = std::fs::remove_file(path);
    let _ = std::fs::remove_dir(parent);
}

pub(crate) async fn sweep_browser_captures(
    auth: &AuthClient,
    scope: &ProfileScope,
    root: Option<&Path>,
) -> Result<(), AudioError> {
    use std::{collections::HashSet, os::windows::fs::MetadataExt, time::Duration};
    let Some(root) = root else { return Ok(()) };
    if std::fs::symlink_metadata(root)
        .map_or(true, |m| !m.is_dir() || m.file_attributes() & 0x400 != 0)
    {
        return Ok(());
    }
    let mut profile = scoped(auth, scope).await?;
    let paths: Vec<String> =
        sqlx::query_scalar("SELECT source_path FROM local_file_queue WHERE device_id=?")
            .bind(scope.device.to_string())
            .fetch_all(&mut profile.database)
            .await
            .map_err(storage_error)?;
    let paths: HashSet<_> = paths.into_iter().collect();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten().take(256) {
            let stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|m| m.elapsed().ok())
                .is_some_and(|age| age > Duration::from_secs(15 * 60));
            let file = entry.path().join("track.mp3");
            if stale && file.to_str().is_some_and(|p| !paths.contains(p)) {
                if let Some(file) = file.to_str() {
                    clean_browser_capture(scope, file);
                }
            }
        }
    }
    Ok(())
}

fn validate_target(request: &FileImportRequest) -> Result<(), AudioError> {
    if request.recording_id.is_none()
        && !request.discovery_id.as_deref().is_some_and(|id| {
            (1..=20).contains(&id.len())
                && !id.starts_with('0')
                && id.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        return Err(AudioError::ExternalSourceMissing);
    }
    Ok(())
}

pub(crate) async fn enqueue_vk(
    auth: &AuthClient,
    scope: &ProfileScope,
    request: FileImportRequest,
    id: &str,
) -> Result<String, AudioError> {
    validate_target(&request)?;
    if !crate::downloads::local_file::valid_vk_audio_id(id) {
        return Err(AudioError::ExternalSourceMissing);
    }
    let mut profile = scoped(auth, scope).await?;
    insert_kind(&mut profile.database, scope.device, request, id, None, "vk").await
}

pub(crate) async fn insert(
    db: &mut SqliteConnection,
    device: Uuid,
    request: FileImportRequest,
    source: &str,
    review_mode: Option<&str>,
) -> Result<String, AudioError> {
    insert_kind(db, device, request, source, review_mode, "file").await
}

async fn insert_kind(
    db: &mut SqliteConnection,
    device: Uuid,
    request: FileImportRequest,
    source: &str,
    review_mode: Option<&str>,
    source_kind: &str,
) -> Result<String, AudioError> {
    let device = device.to_string();
    let recording = request.recording_id.map(|id| id.to_string());
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT operation_id FROM local_file_queue WHERE device_id=?1
           AND (recording_id=?2 OR discovery_id=?3) AND error IS NULL
         ORDER BY rowid LIMIT 1",
    )
    .bind(&device)
    .bind(&recording)
    .bind(&request.discovery_id)
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?;
    let operation = if let Some(id) = existing {
        id
    } else {
        let id = format!("local-file:{}", Uuid::new_v4());
        sqlx::query(
            "DELETE FROM local_file_queue WHERE device_id=?1
             AND (recording_id=?2 OR discovery_id=?3) AND error IS NOT NULL",
        )
        .bind(&device)
        .bind(&recording)
        .bind(&request.discovery_id)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
        sqlx::query(
            "INSERT INTO local_file_queue
             (operation_id,device_id,recording_id,discovery_id,source_path,title,artist,album,duration_ms,review_mode,source_kind)
             VALUES (?,?,?,?,?,?,?,?,?,?,?)",
        )
        .bind(&id)
        .bind(&device)
        .bind(&recording)
        .bind(&request.discovery_id)
        .bind(source)
        .bind(request.title.chars().take(300).collect::<String>())
        .bind(
            request
                .artist
                .map(|value| value.chars().take(300).collect::<String>()),
        )
        .bind(
            request
                .album
                .map(|value| value.chars().take(300).collect::<String>()),
        )
        .bind(request.duration_ms.filter(|ms| *ms > 0))
        .bind(review_mode)
        .bind(source_kind)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
        id
    };
    tx.commit().await.map_err(storage_error)?;
    Ok(operation)
}

impl LocalAudioProfile<'_> {
    pub(crate) async fn has_pending_file(&mut self) -> Result<bool, AudioError> {
        sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM local_file_queue WHERE device_id=? AND error IS NULL)",
        )
        .bind(self.device.to_string())
        .fetch_one(&mut self.database)
        .await
        .map_err(storage_error)
    }
}

pub(crate) async fn claim(
    auth: &AuthClient,
    scope: &ProfileScope,
) -> Result<Option<Selection>, AudioError> {
    let mut profile = scoped(auth, scope).await?;
    // A row left in processing after restart is eligible again. The caller
    // owns the single transfer lease, so only one worker can claim a row.
    sqlx::query_as(
        "UPDATE local_file_queue SET processing=1 WHERE operation_id=(
           SELECT operation_id FROM local_file_queue WHERE device_id=? AND error IS NULL
           ORDER BY processing DESC,rowid LIMIT 1)
         RETURNING operation_id,recording_id,discovery_id,source_path,review_mode,source_kind",
    )
    .bind(scope.device.to_string())
    .fetch_optional(&mut profile.database)
    .await
    .map_err(storage_error)
}

pub(crate) async fn resolved(
    auth: &AuthClient,
    scope: &ProfileScope,
    operation: &str,
    recording: Uuid,
) -> Result<(), AudioError> {
    let mut profile = scoped(auth, scope).await?;
    sqlx::query("UPDATE local_file_queue SET recording_id=? WHERE device_id=? AND operation_id=?")
        .bind(recording.to_string())
        .bind(scope.device.to_string())
        .bind(operation)
        .execute(&mut profile.database)
        .await
        .map_err(storage_error)?;
    Ok(())
}

pub(crate) async fn finish(
    auth: &AuthClient,
    scope: &ProfileScope,
    selection: &Selection,
    recording: Option<Uuid>,
    result: &Result<(), AudioError>,
) -> Result<(), AudioError> {
    let mut profile = scoped(auth, scope).await?;
    let device = scope.device.to_string();
    let mut tx = profile
        .database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    if result.is_ok() {
        sqlx::query(
            "UPDATE provider_observations SET download_requested=0,download_error=NULL
             WHERE device_id=?1 AND download_requested=1 AND
             (recording_id=?2 OR json_extract(display_metadata,'$.discovery_id')=?3)",
        )
        .bind(&device)
        .bind(recording.map(|id| id.to_string()))
        .bind(&selection.discovery_id)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    }
    if matches!(result, Ok(()) | Err(AudioError::DownloadCanceled)) {
        sqlx::query("DELETE FROM local_file_queue WHERE device_id=? AND operation_id=?")
            .bind(&device)
            .bind(&selection.operation_id)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
    } else {
        let error = result
            .as_ref()
            .err()
            .filter(|error| **error != AudioError::DownloadBusy)
            .map(crate::downloads::error_code);
        sqlx::query(
            "UPDATE local_file_queue SET processing=0,error=? WHERE device_id=? AND operation_id=?",
        )
        .bind(error)
        .bind(&device)
        .bind(&selection.operation_id)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    }
    tx.commit().await.map_err(storage_error)?;
    if matches!(result, Ok(()) | Err(AudioError::DownloadCanceled)) {
        clean_browser_capture(scope, &selection.source_path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::profile_db::open_database;

    #[tokio::test]
    async fn vk_source_is_durable_and_does_not_change_other_devices() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.sqlite");
        let device = Uuid::new_v4();
        let other = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let request = || FileImportRequest {
            recording_id: Some(recording),
            discovery_id: None,
            title: "Song".into(),
            artist: None,
            album: None,
            duration_ms: Some(180_000),
        };
        let mut db = open_database(&path).await.unwrap();
        insert(&mut db, other, request(), "other.mp3", None)
            .await
            .unwrap();
        insert(&mut db, device, request(), "missing.mp3", None)
            .await
            .unwrap();
        sqlx::query("UPDATE local_file_queue SET error='FILE_MISSING' WHERE device_id=?")
            .bind(device.to_string())
            .execute(&mut db)
            .await
            .unwrap();
        let id = insert_kind(
            &mut db,
            device,
            request(),
            "-123_456_ab0123456789cd3456",
            None,
            "vk",
        )
        .await
        .unwrap();
        assert_eq!(
            insert_kind(
                &mut db,
                device,
                request(),
                "-123_456_ab0123456789cd3456",
                None,
                "vk"
            )
            .await
            .unwrap(),
            id
        );
        db.close().await.unwrap();
        let mut db = open_database(&path).await.unwrap();
        let rows: Vec<(String, String, String)> =
            sqlx::query_as("SELECT device_id,source_path,source_kind FROM local_file_queue")
                .fetch_all(&mut db)
                .await
                .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.contains(&(
            device.to_string(),
            "-123_456_ab0123456789cd3456".into(),
            "vk".into()
        )));
        assert!(rows.contains(&(other.to_string(), "other.mp3".into(), "file".into())));
    }

    #[tokio::test]
    async fn repeated_selection_is_durable_and_failed_file_can_be_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.sqlite");
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let request = || FileImportRequest {
            recording_id: Some(recording),
            discovery_id: None,
            title: "Song".into(),
            artist: None,
            album: None,
            duration_ms: Some(1000),
        };
        let mut db = open_database(&path).await.unwrap();
        insert(&mut db, device, request(), "first.mp3", None)
            .await
            .unwrap();
        insert(&mut db, device, request(), "second.mp3", None)
            .await
            .unwrap();
        db.close().await.unwrap();
        let mut db = open_database(&path).await.unwrap();
        let rows: Vec<String> = sqlx::query_scalar("SELECT source_path FROM local_file_queue")
            .fetch_all(&mut db)
            .await
            .unwrap();
        assert_eq!(rows, vec!["first.mp3"]);
        sqlx::query("UPDATE local_file_queue SET error='FILE_MISSING'")
            .execute(&mut db)
            .await
            .unwrap();
        insert(&mut db, device, request(), "replacement.mp3", None)
            .await
            .unwrap();
        let rows: Vec<(String, Option<String>)> =
            sqlx::query_as("SELECT source_path,error FROM local_file_queue")
                .fetch_all(&mut db)
                .await
                .unwrap();
        assert_eq!(rows, vec![("replacement.mp3".into(), None)]);
    }
}

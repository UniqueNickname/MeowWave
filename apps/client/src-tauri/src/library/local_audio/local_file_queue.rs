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

fn validate_target(request: &FileImportRequest) -> Result<(), AudioError> {
    if request.recording_id.is_none()
        && !request
            .discovery_id
            .as_deref()
            .is_some_and(|id| meowwave_native_music::discovery_id::Entity::Track.valid(id))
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
        if let Some(id) = recording {
            if crate::storage_delivery::ready_only() {
                // The committed local file is the sole source of this exact-byte offer.
                let digest: Vec<u8> =
                    sqlx::query_scalar("SELECT sha256 FROM managed_audio WHERE recording_id=?")
                        .bind(id.to_string())
                        .fetch_one(&mut *tx)
                        .await
                        .map_err(storage_error)?;
                crate::library::storage_audio_sync::offer_bulk_import(
                    &mut tx,
                    scope.device,
                    id,
                    &digest,
                )
                .await
                .map_err(storage_error)?;
            } else {
                crate::library::storage_audio_sync::explicit(&mut tx, scope.device, id)
                    .await
                    .map_err(storage_error)?;
            }
            auth.wake.notice(crate::profile_work::wake::Lane::Reports);
        }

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
    tx.commit().await.map_err(storage_error)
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

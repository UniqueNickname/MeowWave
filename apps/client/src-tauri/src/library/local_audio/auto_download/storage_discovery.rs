//! Durable canonical local transfer intents. No provider search or audio work.
use super::*;
use crate::library::{catalog::file_import, storage_audio_sync};

pub(crate) async fn enqueue(
    auth: &AuthClient,
    discovery_id: &str,
    youtube_id: Option<&str>,
    ignore_duration: bool,
) -> Result<String, AudioError> {
    if !meowwave_native_music::discovery_id::Entity::Track.valid(discovery_id)
        || youtube_id.is_some_and(|id| !crate::music::MusicProvider::Youtube.valid_id(id))
        || (youtube_id.is_none() && ignore_duration)
    {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    let scope = crate::library::local_profile::profile_scope(auth)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let recording = file_import::resolve(auth, &scope, None, Some(discovery_id)).await?;
    let mut profile = LocalAudioProfile::open(auth, Some(&scope.path)).await?;
    if profile.device != scope.device {
        return Err(AudioError::AudioProfileUnavailable);
    }
    if youtube_id.is_none() {
        if let Some((asset, _)) = profile
            .verified_managed_for_download(recording.id, Some(discovery_id))
            .await?
        {
            profile
                .acknowledge_ready_download(recording.id, &asset)
                .await?;
            return Ok("storage".to_owned());
        }
    }
    let mut tx = profile
        .database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let sync_id = enqueue_sync(
        &mut tx,
        scope.device,
        recording.id,
        youtube_id,
        ignore_duration,
    )
    .await?;
    sqlx::query(
        "INSERT INTO storage_discovery_downloads(device_id,recording_id,operation_id,sync_op_id,discovery_id,title,artist,duration_ms,youtube_id,ignore_duration)
         VALUES(?,?,?,?,?,?,?,?,?,?) ON CONFLICT(device_id,recording_id) DO UPDATE SET sync_op_id=excluded.sync_op_id,
          discovery_id=excluded.discovery_id,title=excluded.title,artist=excluded.artist,duration_ms=excluded.duration_ms,
          youtube_id=excluded.youtube_id,ignore_duration=excluded.ignore_duration,error=NULL,next_attempt_at=0",
    )
    .bind(scope.device.to_string()).bind(recording.id.to_string()).bind(format!("storage:{}",Uuid::new_v4()))
    .bind(sync_id).bind(discovery_id).bind(recording.title).bind(recording.artist)
    .bind(recording.duration_ms.and_then(|ms| i64::try_from(ms).ok())).bind(youtube_id).bind(ignore_duration)
    .execute(&mut *tx).await.map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)?;
    auth.wake.notice(crate::profile_work::wake::Lane::Reports);
    auth.wake.notice(crate::profile_work::wake::Lane::Downloads);
    Ok(youtube_id.map_or_else(
        || "storage".to_owned(),
        |id| format!("external:youtube:{id}"),
    ))
}

async fn enqueue_sync(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    youtube_id: Option<&str>,
    ignore_duration: bool,
) -> Result<String, AudioError> {
    match youtube_id {
        Some(id) => {
            storage_audio_sync::manual_youtube(db, device, recording, id, ignore_duration).await
        }
        None => storage_audio_sync::explicit(db, device, recording).await,
    }
    .map_err(storage_error)
}

/// Start or resume a canonical local transfer. The sync operation and local
/// queue row are one transaction; the caller can stop foreground waiting
/// without losing the intent needed to fetch the ready bytes later.
pub(crate) async fn enqueue_catalog(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Uuid,
    manual: Option<(&str, bool)>,
) -> Result<String, AudioError> {
    let existing:Option<(String,Option<String>,bool,Option<String>)>=sqlx::query_as(
        "SELECT sync_op_id,youtube_id,ignore_duration,error FROM storage_discovery_downloads WHERE device_id=? AND recording_id=?")
        .bind(device.to_string()).bind(recording.to_string()).fetch_optional(&mut *db).await.map_err(storage_error)?;
    if let Some((op, selected, ignore, None)) = &existing {
        if manual.is_none()
            || manual.is_some_and(|(id, ignore_requested)| {
                selected.as_deref() == Some(id) && *ignore == ignore_requested
            })
        {
            return Ok(op.clone());
        }
    }
    let (youtube, ignore) = manual
        .map(|(id, ignore)| (Some(id), ignore))
        .unwrap_or((None, false));
    let op = enqueue_sync(db, device, recording, youtube, ignore).await?;
    sqlx::query("INSERT INTO storage_discovery_downloads(device_id,recording_id,operation_id,sync_op_id,discovery_id,title,artist,duration_ms,youtube_id,ignore_duration)
        VALUES(?1,?2,?3,?4,NULL,coalesce((SELECT json_extract(payload,'$.title') FROM cached_entities WHERE kind='recording' AND entity_id=?2),?2),
        (SELECT json_extract(payload,'$.artists[0].name') FROM cached_entities WHERE kind='recording' AND entity_id=?2),
        (SELECT json_extract(payload,'$.duration_ms') FROM cached_entities WHERE kind='recording' AND entity_id=?2),?5,?6)
        ON CONFLICT(device_id,recording_id) DO UPDATE SET sync_op_id=excluded.sync_op_id,youtube_id=excluded.youtube_id,
        ignore_duration=excluded.ignore_duration,error=NULL,next_attempt_at=0")
        .bind(device.to_string()).bind(recording.to_string()).bind(format!("storage:{}",Uuid::new_v4())).bind(&op).bind(youtube).bind(ignore)
        .execute(db).await.map_err(storage_error)?;
    Ok(op)
}

type Ready = (String, String, Option<String>, Option<String>, bool);

pub(super) async fn next(
    profile: &mut LocalAudioProfile<'_>,
) -> Result<Option<Candidate>, AudioError> {
    let row:Option<Ready> = sqlx::query_as(
        "SELECT recording_id,sync_op_id,discovery_id,youtube_id,ignore_duration
         FROM storage_discovery_downloads d WHERE device_id=? AND error IS NULL AND next_attempt_at<=unixepoch()
         AND NOT EXISTS(SELECT 1 FROM local_file_queue f WHERE f.device_id=d.device_id AND f.recording_id=d.recording_id AND f.error IS NULL)
         ORDER BY youtube_id IS NULL,next_attempt_at,operation_id LIMIT 1",
    ).bind(profile.device.to_string()).fetch_optional(&mut profile.database).await.map_err(storage_error)?;
    row.map(|(recording, op, discovery, youtube_id, ignore_duration)| {
        Ok(Candidate {
            scope: ProfileScope {
                path: profile.path.clone(),
                device: profile.device,
            },
            recording: Uuid::parse_str(&recording)
                .map_err(|_| AudioError::AudioLinkStorageUnavailable)?,
            discovery_id: discovery,
            youtube_id,
            ignore_duration,
            storage_operation: Some(op),
        })
    })
    .transpose()
}

pub(super) async fn finish(
    profile: &mut LocalAudioProfile<'_>,
    candidate: &Candidate,
    result: &Result<(), AudioError>,
) -> Result<(), AudioError> {
    let Some(op) = candidate.storage_operation.as_deref() else {
        return Ok(());
    };
    if matches!(result, Ok(()) | Err(AudioError::DownloadCanceled)) {
        sqlx::query("DELETE FROM storage_discovery_downloads WHERE device_id=? AND sync_op_id=?")
            .bind(profile.device.to_string())
            .bind(op)
            .execute(&mut profile.database)
            .await
            .map_err(storage_error)?;
    } else {
        let waiting = matches!(
            result,
            Err(AudioError::DownloadStorageWaiting | AudioError::DownloadBusy)
        );
        let error = result
            .as_ref()
            .err()
            .filter(|_| !waiting)
            .map(crate::downloads::error_code);
        sqlx::query("UPDATE storage_discovery_downloads SET error=?,next_attempt_at=unixepoch()+? WHERE device_id=? AND sync_op_id=?")
            .bind(error).bind(if waiting {15} else {300}).bind(profile.device.to_string()).bind(op)
            .execute(&mut profile.database).await.map_err(storage_error)?;
    }
    Ok(())
}

pub(super) async fn retry(
    profile: &mut LocalAudioProfile<'_>,
    operation: &str,
) -> Result<bool, AudioError> {
    let mut tx = profile
        .database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let row:Option<(String,Option<String>,bool)>=sqlx::query_as(
        "SELECT recording_id,youtube_id,ignore_duration FROM storage_discovery_downloads WHERE device_id=? AND operation_id=? AND error IS NOT NULL",
    ).bind(profile.device.to_string()).bind(operation).fetch_optional(&mut *tx).await.map_err(storage_error)?;
    let Some((id, youtube, ignore)) = row else {
        return Ok(false);
    };
    let recording = Uuid::parse_str(&id).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let op = enqueue_sync(
        &mut tx,
        profile.device,
        recording,
        youtube.as_deref(),
        ignore,
    )
    .await?;
    sqlx::query("UPDATE storage_discovery_downloads SET sync_op_id=?,error=NULL,next_attempt_at=0 WHERE device_id=? AND operation_id=?")
        .bind(op).bind(profile.device.to_string()).bind(operation).execute(&mut *tx).await.map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)?;
    profile
        .wake
        .notice(crate::profile_work::wake::Lane::Reports);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[tokio::test]
    async fn canonical_and_manual_demands_are_durable_without_a_client_source_probe() {
        let dir = tempfile::tempdir().unwrap();
        let mut db = crate::library::profile_db::open_database(&dir.path().join("profile.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let ordinary = enqueue_sync(&mut db, device, recording, None, false)
            .await
            .unwrap();
        let manual = enqueue_sync(&mut db, device, recording, Some("synthetic01"), true)
            .await
            .unwrap();
        for (op, payload) in [
            (ordinary, serde_json::json!({"action":"explicit"})),
            (
                manual,
                serde_json::json!({"action":"manual_youtube","youtube_id":"synthetic01","ignore_duration":true}),
            ),
        ] {
            let (entity, value): (String, String) = sqlx::query_as(
                "SELECT entity_id,payload FROM outbox WHERE op_id=? AND state='pending'",
            )
            .bind(op)
            .fetch_one(&mut db)
            .await
            .unwrap();
            assert_eq!(entity, format!("{device}/{recording}"));
            assert_eq!(
                serde_json::from_str::<serde_json::Value>(&value).unwrap(),
                payload
            );
        }
    }
    #[tokio::test]
    async fn catalog_transfer_reuses_pending_scope_and_survives_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.sqlite");
        let mut db = crate::library::profile_db::open_database(&path)
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let other = Uuid::new_v4();
        let recording = Uuid::new_v4();
        let op = enqueue_catalog(&mut db, device, recording, None)
            .await
            .unwrap();
        assert_eq!(
            enqueue_catalog(&mut db, device, recording, None)
                .await
                .unwrap(),
            op
        );
        let second = enqueue_catalog(&mut db, other, recording, None)
            .await
            .unwrap();
        assert_ne!(op, second);
        db.close().await.unwrap();
        let mut db = crate::library::profile_db::open_database(&path)
            .await
            .unwrap();
        let row:(String,Option<String>,Option<String>)=sqlx::query_as("SELECT sync_op_id,discovery_id,error FROM storage_discovery_downloads WHERE device_id=? AND recording_id=?")
            .bind(device.to_string()).bind(recording.to_string()).fetch_one(&mut db).await.unwrap();
        assert_eq!(row, (op, None, None));
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind='storage_audio'")
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(count, 2);
    }
}

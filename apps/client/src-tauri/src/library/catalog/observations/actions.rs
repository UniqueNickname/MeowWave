use sqlx::{Connection, SqliteConnection};

use super::*;
use crate::downloads::ExternalAction;

pub(crate) async fn request_external_action(
    state: &AuthClient,
    provider: MusicProvider,
    external_id: String,
    title: String,
    duration_ms: Option<u64>,
    action: ExternalAction,
    metadata: Option<super::super::display_metadata::DisplayMetadata>,
) -> Result<(), AuthError> {
    if matches!(provider, MusicProvider::Flacora | MusicProvider::Monochrome)
        && !matches!(action, ExternalAction::Download)
    {
        return Err(AuthError::ValidationFailed);
    }
    let ignore_duration = matches!(action, ExternalAction::DownloadYoutubeIgnoreDuration);
    let manual_youtube = matches!(
        action,
        ExternalAction::DownloadYoutube | ExternalAction::DownloadYoutubeIgnoreDuration
    );
    if matches!(
        action,
        ExternalAction::Download
            | ExternalAction::DownloadYoutube
            | ExternalAction::DownloadYoutubeIgnoreDuration
    ) && !duration_ms.is_some_and(|duration| (1..=1_200_000).contains(&duration))
    {
        return Err(AuthError::ValidationFailed);
    }
    let scope = crate::library::local_profile::profile_scope(state).await?;
    if manual_youtube {
        if provider != MusicProvider::Youtube || !provider.valid_id(&external_id) {
            return Err(AuthError::ValidationFailed);
        }
        let expected = duration_ms.ok_or(AuthError::ValidationFailed)?;
        let key = external_id.clone();
        let actual = tauri::async_runtime::spawn_blocking(move || {
            meowwave_native_music::probe_youtube_duration(&key)
        })
        .await
        .map_err(|_| AuthError::ServiceUnavailable)?
        .map_err(|_| AuthError::ServiceUnavailable)?;
        if !ignore_duration && actual.abs_diff(expected) > 5_000 {
            return Err(AuthError::ValidationFailed);
        }
    }
    let _lease = hold_profile_scope(state, &scope).await?;
    let mut db = open_database(&scope.path).await?;
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    insert(
        &mut tx,
        scope.device,
        provider,
        &external_id,
        &title,
        duration_ms,
    )
    .await?;
    let discovery_id = metadata
        .as_ref()
        .and_then(|value| value.discovery_id.clone());
    if let Some(metadata) = metadata {
        super::super::display_metadata::save(
            &mut tx,
            scope.device,
            provider,
            &external_id,
            metadata,
        )
        .await
        .map_err(storage_error)?;
    }
    match action {
        ExternalAction::Like => {
            sqlx::query(
                "UPDATE provider_observations SET like_op=coalesce(like_op, ?)
                 WHERE device_id=? AND provider=? AND external_key=?",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(scope.device.to_string())
            .bind(provider.as_str())
            .bind(&external_id)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        }
        ExternalAction::Download
        | ExternalAction::DownloadYoutube
        | ExternalAction::DownloadYoutubeIgnoreDuration => {
            sqlx::query(
                "UPDATE provider_observations SET download_requested=1, download_after=0,
                 next_attempt_at=0, download_error=NULL, manual_youtube=?, ignore_duration=?
                 WHERE device_id=? AND provider=? AND external_key=?",
            )
            .bind(manual_youtube)
            .bind(ignore_duration)
            .bind(scope.device.to_string())
            .bind(provider.as_str())
            .bind(&external_id)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
            if let Some(discovery_id) = discovery_id {
                retire_failed_sources(&mut tx, scope.device, &discovery_id, provider, &external_id)
                    .await?;
            }
        }
    }
    tx.commit().await.map_err(storage_error)?;
    state.wake.notice(crate::profile_work::wake::Lane::Reports);
    Ok(())
}

async fn retire_failed_sources(
    db: &mut SqliteConnection,
    device: Uuid,
    discovery_id: &str,
    provider: MusicProvider,
    external_id: &str,
) -> Result<(), AuthError> {
    sqlx::query(
        "UPDATE provider_observations SET download_requested=0
         WHERE device_id=? AND download_requested=1 AND recording_id IS NOT NULL
           AND json_extract(display_metadata,'$.discovery_id')=?
           AND (provider<>? OR external_key<>?)
           AND download_error IN ('EXTERNAL_SOURCE_MISSING','EXTERNAL_PROVIDER_UNAVAILABLE','EXTERNAL_YT_DLP_MISSING',
               'EXTERNAL_AUDIO_UNAVAILABLE','DOWNLOAD_IDENTITY_MISMATCH','DOWNLOAD_SOURCE_REVIEW_REQUIRED',
                'EXTERNAL_PROVIDER_AUTHENTICATION_REQUIRED','AUDIO_FORMAT_UNSUPPORTED')",
    )
    .bind(device.to_string())
    .bind(discovery_id)
    .bind(provider.as_str())
    .bind(external_id)
    .execute(db)
    .await
    .map_err(storage_error)?;
    Ok(())
}

pub(super) async fn reconcile_likes(
    db: &mut SqliteConnection,
    device: Uuid,
) -> Result<(), AuthError> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let pending: Option<(String, String)> = sqlx::query_as(
        "WITH RECURSIVE candidates(id,op) AS (
           SELECT recording_id,like_op FROM provider_observations
           WHERE device_id=? AND like_op IS NOT NULL AND recording_id IS NOT NULL
           UNION
           SELECT json_extract(r.payload,'$.recording_id'),c.op
           FROM candidates c JOIN cached_entities r
             ON r.kind='recording_redirect' AND r.entity_id=c.id
         )
         SELECT c.id,c.op FROM candidates c JOIN cached_entities r
           ON r.kind='recording' AND r.entity_id=c.id
         WHERE EXISTS(SELECT 1 FROM sync_state WHERE scope='library' AND include_likes=1)
           AND NOT EXISTS(SELECT 1 FROM cached_entities d
                          WHERE d.kind='recording_redirect' AND d.entity_id=c.id)
           AND NOT EXISTS(SELECT 1 FROM outbox o WHERE o.kind='like'
                          AND o.entity_id=c.id AND o.state='conflict')
         ORDER BY c.op LIMIT 1",
    )
    .bind(device.to_string())
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?;
    if let Some((recording, operation)) = pending {
        let parse = |id: &str| Uuid::parse_str(id).map_err(|_| AuthError::SyncStorageUnavailable);
        crate::library::likes::enqueue_in_transaction(
            &mut tx,
            parse(&recording)?,
            parse(&operation)?,
            true,
        )
        .await?;
        sqlx::query(
            "UPDATE provider_observations SET like_op=NULL WHERE device_id=? AND like_op=?",
        )
        .bind(device.to_string())
        .bind(operation)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
    }
    tx.commit().await.map_err(storage_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn replacing_a_failed_download_keeps_other_tracks_and_active_requests() {
        let root = tempfile::tempdir().unwrap();
        let mut db = open_database(&root.path().join("profile.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4().to_string();
        for (key, discovery_id, error) in [
            ("101", "123", Some("EXTERNAL_AUDIO_UNAVAILABLE")),
            ("102", "123", None),
            ("103", "123", Some("DOWNLOAD_BUSY")),
            ("104", "456", Some("EXTERNAL_AUDIO_UNAVAILABLE")),
        ] {
            insert(
                &mut db,
                device,
                MusicProvider::HitmosFm,
                key,
                "Song",
                Some(180_000),
            )
            .await
            .unwrap();
            sqlx::query(
                "UPDATE provider_observations SET recording_id=?, download_requested=1,
                    download_error=?, display_metadata=json_object('discovery_id', ?)
                 WHERE external_key=?",
            )
            .bind(&recording)
            .bind(error)
            .bind(discovery_id)
            .bind(key)
            .execute(&mut db)
            .await
            .unwrap();
        }
        retire_failed_sources(&mut db, device, "123", MusicProvider::HitmosFm, "102")
            .await
            .unwrap();
        let rows: Vec<(String, bool)> = sqlx::query_as(
            "SELECT external_key,download_requested FROM provider_observations ORDER BY external_key",
        )
        .fetch_all(&mut db)
        .await
        .unwrap();
        assert_eq!(
            rows,
            vec![
                ("101".into(), false),
                ("102".into(), true),
                ("103".into(), true),
                ("104".into(), true)
            ]
        );
    }
}

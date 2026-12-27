use super::*;

pub(crate) async fn playlist_enabled(
    auth: &AuthClient,
    playlist: Uuid,
) -> Result<bool, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM playlist_download_intents WHERE device_id=? AND playlist_id=?)",
    )
    .bind(profile.device.to_string())
    .bind(playlist.to_string())
    .fetch_one(&mut profile.database)
    .await
    .map_err(storage_error)
}

pub(crate) async fn set_playlist_enabled(
    auth: &AuthClient,
    playlist: Uuid,
    enabled: bool,
) -> Result<bool, AudioError> {
    let mut profile = LocalAudioProfile::open(auth, None).await?;
    let device = profile.device;
    set(&mut profile.database, device, playlist, enabled).await?;
    auth.wake.notice(crate::profile_work::wake::Lane::Reports);
    Ok(enabled)
}

async fn set(
    db: &mut SqliteConnection,
    device: Uuid,
    playlist: Uuid,
    enabled: bool,
) -> Result<(), AudioError> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let device = device.to_string();
    let playlist = playlist.to_string();
    if enabled {
        let exists: bool =
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM playlist_cards WHERE entity_id=?)")
                .bind(&playlist)
                .fetch_one(&mut *tx)
                .await
                .map_err(storage_error)?;
        if !exists {
            return Err(AudioError::AudioProfileUnavailable);
        }
        let inserted = sqlx::query(
            "INSERT OR IGNORE INTO playlist_download_intents (device_id,playlist_id) VALUES (?,?)",
        )
        .bind(&device)
        .bind(&playlist)
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?
        .rows_affected();
        if inserted != 0 {
            // Explicitly re-enabling a collection is a new download request.
            sqlx::query(
                "UPDATE auto_download_intents SET suppressed=0,next_attempt_at=0,download_error=NULL
                 WHERE device_id=?1 AND recording_id IN
                 (SELECT recording_id FROM playlist_download_tracks WHERE device_id=?1 AND playlist_id=?2)",
            )
            .bind(&device)
            .bind(&playlist)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
        }
    } else {
        sqlx::query("DELETE FROM playlist_download_intents WHERE device_id=? AND playlist_id=?")
            .bind(&device)
            .bind(&playlist)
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
    async fn playlist_intent_is_durable_and_shared_tracks_keep_other_reasons() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.sqlite");
        let mut db = open_database(&path).await.unwrap();
        let [device, other, first, second, track, added] = std::array::from_fn(|_| Uuid::new_v4());
        for playlist in [first, second] {
            sqlx::query("INSERT INTO cached_entities VALUES ('playlist',?,1,?)")
                .bind(playlist.to_string())
                .bind(serde_json::json!({"id":playlist,"title":"Mix","revision":1}).to_string())
                .execute(&mut db)
                .await
                .unwrap();
        }
        for id in [track, added] {
            sqlx::query("INSERT INTO cached_entities VALUES ('recording',?,1,'{}')")
                .bind(id.to_string())
                .execute(&mut db)
                .await
                .unwrap();
        }
        for (playlist, recording) in [(first, track), (second, track)] {
            let item = Uuid::new_v4();
            sqlx::query("INSERT INTO cached_entities VALUES ('playlist_item',?,1,?)")
                .bind(item.to_string())
                .bind(serde_json::json!({"id":item,"playlist_id":playlist,"recording_id":recording,"position":0}).to_string())
                .execute(&mut db)
                .await
                .unwrap();
        }
        set(&mut db, device, first, true).await.unwrap();
        set(&mut db, device, second, true).await.unwrap();
        let owner = Uuid::new_v4().to_string();
        let payload = serde_json::json!({"metadata": {
            "discovery_id": "mc-t-166869518053498880",
            "discovery_album_id": "mc-a-166731820849745920"
        }})
        .to_string();
        sqlx::query("UPDATE cached_entities SET payload=? WHERE entity_id=?")
            .bind(&payload)
            .bind(track.to_string())
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO cached_entities VALUES ('recording',?,1,?)")
            .bind(&owner)
            .bind(payload)
            .execute(&mut db)
            .await
            .unwrap();
        sqlx::query("INSERT INTO managed_audio(recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,relative_path)
             VALUES (?,'asset','Warmaster',1,zeroblob(32),129000,1,'track.m4a')")
            .bind(&owner).execute(&mut db).await.unwrap();
        let targets: Vec<String> =
            sqlx::query_scalar("SELECT recording_id FROM playlist_download_tracks")
                .fetch_all(&mut db)
                .await
                .unwrap();
        assert_eq!(targets, vec![owner.clone(), owner]);
        sqlx::query("DELETE FROM managed_audio")
            .execute(&mut db)
            .await
            .unwrap();
        reconcile(&mut db, device).await.unwrap();
        db.close().await.unwrap();
        let mut db = open_database(&path).await.unwrap();
        let item = Uuid::new_v4();
        sqlx::query("INSERT INTO cached_entities VALUES ('playlist_item',?,1,?)")
            .bind(item.to_string())
            .bind(serde_json::json!({"id":item,"playlist_id":second,"recording_id":added,"position":1}).to_string())
            .execute(&mut db)
            .await
            .unwrap();
        set(&mut db, device, first, false).await.unwrap();
        reconcile(&mut db, device).await.unwrap();
        reconcile(&mut db, other).await.unwrap();
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM auto_download_intents WHERE device_id=?")
                .bind(device.to_string())
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(count, 2);
        // New content is discovered after reopen; suppression survives reconciliation.
        super::super::manual::discard_row(&mut db, device, &format!("auto:{added}"))
            .await
            .unwrap();
        reconcile(&mut db, device).await.unwrap();
        let suppressed: bool = sqlx::query_scalar(
            "SELECT suppressed FROM auto_download_intents WHERE device_id=? AND recording_id=?",
        )
        .bind(device.to_string())
        .bind(added.to_string())
        .fetch_one(&mut db)
        .await
        .unwrap();
        assert!(suppressed);
        let count: i64 =
            sqlx::query_scalar("SELECT count(*) FROM auto_download_intents WHERE device_id=?")
                .bind(other.to_string())
                .fetch_one(&mut db)
                .await
                .unwrap();
        assert_eq!(count, 0);
        set(&mut db, device, second, false).await.unwrap();
        reconcile(&mut db, device).await.unwrap();
        let count: i64 = sqlx::query_scalar("SELECT count(*) FROM auto_download_intents")
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_eq!(count, 0);
    }
}

use sqlx::SqliteConnection;

use super::*;
use crate::downloads::ExternalPlaylistInput;

pub(crate) async fn request(
    state: &AuthClient,
    input: ExternalPlaylistInput,
) -> Result<(), AuthError> {
    let scope = crate::library::local_profile::profile_scope(state).await?;
    let _lease = hold_profile_scope(state, &scope).await?;
    let mut db = open_database(&scope.path).await?;
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    let existing: Option<(String, String, String, String)> = sqlx::query_as(
        "SELECT device_id,provider,external_key,playlist_id FROM external_playlist_intents
         WHERE operation_id=?",
    )
    .bind(input.operation_id.to_string())
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?;
    let expected = (
        scope.device.to_string(),
        input.provider.as_str().to_owned(),
        input.external_id.clone(),
        input.playlist_id.to_string(),
    );
    if let Some(existing) = existing {
        return if existing == expected {
            Ok(())
        } else {
            Err(AuthError::SyncConflict)
        };
    }
    let valid: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM playlist_cards WHERE entity_id=?
         AND json_extract(payload,'$.creation_status') IS NULL)",
    )
    .bind(input.playlist_id.to_string())
    .fetch_one(&mut *tx)
    .await
    .map_err(storage_error)?;
    if !valid {
        return Err(AuthError::PlaylistNotFound);
    }
    insert(
        &mut tx,
        scope.device,
        input.provider,
        &input.external_id,
        &input.title,
        input.duration_ms,
    )
    .await?;
    sqlx::query(
        "INSERT INTO external_playlist_intents
         (operation_id,device_id,provider,external_key,playlist_id) VALUES (?,?,?,?,?)",
    )
    .bind(input.operation_id.to_string())
    .bind(expected.0)
    .bind(expected.1)
    .bind(expected.2)
    .bind(expected.3)
    .execute(&mut *tx)
    .await
    .map_err(storage_error)?;
    tx.commit().await.map_err(storage_error)?;
    state.wake.notice(crate::profile_work::wake::Lane::Reports);
    Ok(())
}

pub(super) async fn reconcile(db: &mut SqliteConnection, device: Uuid) -> Result<(), AuthError> {
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(storage_error)?;
    // Canonical redirects are followed before constructing the playlist operation.
    let pending: Option<(String, String, String, i64)> = sqlx::query_as(
        "WITH RECURSIVE candidates(op,playlist,recording) AS (
           SELECT i.operation_id,i.playlist_id,p.recording_id
           FROM external_playlist_intents i JOIN provider_observations p
             ON (p.device_id,p.provider,p.external_key)=(i.device_id,i.provider,i.external_key)
           WHERE i.device_id=? AND i.state='pending' AND p.recording_id IS NOT NULL
           UNION
           SELECT c.op,c.playlist,json_extract(r.payload,'$.recording_id')
           FROM candidates c JOIN cached_entities r
             ON r.kind='recording_redirect' AND r.entity_id=c.recording
         )
         SELECT c.op,c.playlist,c.recording,max(
           json_extract(p.payload,'$.revision'),
           coalesce((SELECT max(confirmed_revision) FROM outbox
             WHERE entity_id=c.playlist AND kind IN ('playlist_edit','playlist_item')
               AND state='acknowledged'),0))
         FROM candidates c JOIN cached_entities r ON r.kind='recording' AND r.entity_id=c.recording
         JOIN playlist_cards p ON p.entity_id=c.playlist
         WHERE json_extract(p.payload,'$.creation_status') IS NULL
           AND NOT EXISTS (SELECT 1 FROM cached_entities d
                           WHERE d.kind='recording_redirect' AND d.entity_id=c.recording)
         ORDER BY c.op LIMIT 1",
    )
    .bind(device.to_string())
    .fetch_optional(&mut *tx)
    .await
    .map_err(storage_error)?;
    if let Some((op, playlist, recording, revision)) = pending {
        let payload = json!({"action":"insert","item_id":op,"recording_id":recording});
        sqlx::query(
            "INSERT INTO outbox (op_id,kind,entity_id,base_version,payload)
             VALUES (?,'playlist_item',?,?,?)",
        )
        .bind(&op)
        .bind(playlist)
        .bind(revision)
        .bind(payload.to_string())
        .execute(&mut *tx)
        .await
        .map_err(storage_error)?;
        sqlx::query("UPDATE external_playlist_intents SET state='queued' WHERE operation_id=?")
            .bind(op)
            .execute(&mut *tx)
            .await
            .map_err(storage_error)?;
    }
    tx.commit().await.map_err(storage_error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn external_playlist_replay_waits_for_canonical_and_survives_restart() {
        tauri::async_runtime::block_on(async {
            let root = tempfile::tempdir().unwrap();
            let path = root.path().join("profile.sqlite");
            let mut db = open_database(&path).await.unwrap();
            let [device, other, playlist, op, provisional, canonical] =
                std::array::from_fn(|_| Uuid::new_v4());
            sqlx::query("INSERT INTO cached_entities VALUES ('playlist',?,1,?)")
                .bind(playlist.to_string())
                .bind(json!({"id":playlist,"title":"Mix","revision":1,"item_count":0}).to_string())
                .execute(&mut db)
                .await
                .unwrap();
            insert(
                &mut db,
                device,
                MusicProvider::Youtube,
                "abcdefghijk",
                "Track",
                Some(1000),
            )
            .await
            .unwrap();
            sqlx::query(
                "INSERT INTO external_playlist_intents
                 (operation_id,device_id,provider,external_key,playlist_id)
                 VALUES (?,?,'youtube','abcdefghijk',?)",
            )
            .bind(op.to_string())
            .bind(device.to_string())
            .bind(playlist.to_string())
            .execute(&mut db)
            .await
            .unwrap();
            reconcile(&mut db, device).await.unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM outbox")
                    .fetch_one(&mut db)
                    .await
                    .unwrap(),
                0
            );
            sqlx::query("UPDATE provider_observations SET recording_id=?")
                .bind(provisional.to_string())
                .execute(&mut db)
                .await
                .unwrap();
            for (kind, id, body) in [
                (
                    "recording_redirect",
                    provisional,
                    json!({"recording_id":canonical}),
                ),
                ("recording", canonical, json!({"id":canonical})),
            ] {
                sqlx::query("INSERT INTO cached_entities VALUES (?,?,1,?)")
                    .bind(kind)
                    .bind(id.to_string())
                    .bind(body.to_string())
                    .execute(&mut db)
                    .await
                    .unwrap();
            }
            db.close().await.unwrap();
            let mut db = open_database(&path).await.unwrap();
            reconcile(&mut db, other).await.unwrap();
            assert_eq!(
                sqlx::query_scalar::<_, i64>("SELECT count(*) FROM outbox")
                    .fetch_one(&mut db)
                    .await
                    .unwrap(),
                0
            );
            reconcile(&mut db, device).await.unwrap();
            reconcile(&mut db, device).await.unwrap();
            let rows: Vec<(String, String, String)> = sqlx::query_as(
                "SELECT op_id, entity_id, json_extract(payload,'$.recording_id') FROM outbox",
            )
            .fetch_all(&mut db)
            .await
            .unwrap();
            assert_eq!(
                rows,
                [(op.to_string(), playlist.to_string(), canonical.to_string())]
            );
        });
    }
}

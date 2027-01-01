use super::*;

#[test]
fn reviews_latest_rename_and_preserves_item_edits() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = crate::library::profile_db::fixture::create(&path).await;
        let [playlist, blocked, latest, item, cover] = std::array::from_fn(|_| Uuid::new_v4());
        let entity = playlist.to_string();
        for (op, kind, payload, state) in [
            (
                blocked,
                "playlist_edit",
                json!({"title":"First mix","description":"Local notes","cover":cover}),
                "conflict",
            ),
            (
                item,
                "playlist_item",
                json!({"action":"remove","item_id":item}),
                "pending",
            ),
            (
                latest,
                "playlist_edit",
                json!({"title":"Latest mix"}),
                "pending",
            ),
        ] {
            sqlx::query("INSERT INTO outbox (kind,entity_id,op_id,base_version,payload,state) VALUES (?,?,?,3,?,?)")
                .bind(kind).bind(&entity).bind(op.to_string()).bind(payload.to_string())
                .bind(state).execute(&mut database).await.unwrap();
        }
        sqlx::query("INSERT INTO cached_entities VALUES ('playlist', ?, 3, ?)")
            .bind(&entity)
            .bind(
                json!({"id":playlist,"title":"Server mix","revision":3,"item_count":0}).to_string(),
            )
            .execute(&mut database)
            .await
            .unwrap();
        let conflicts = read_rename_conflicts(&mut database).await.unwrap();
        assert_eq!(conflicts.len(), 1);
        assert_eq!(conflicts[0].op_id, blocked.to_string());
        assert_eq!(conflicts[0].title.as_deref(), Some("Latest mix"));
        assert_eq!(conflicts[0].description.as_deref(), Some("Local notes"));
        assert_eq!(conflicts[0].cover, Some(cover.to_string()));
        assert_eq!(conflicts[0].server_title.as_deref(), Some("Server mix"));
        assert!(!conflicts[0].can_retry);
        assert_eq!(
            resolve_rename(&mut database, blocked, RenameResolution::Retry, Some(3)).await,
            Err(AuthError::SyncConflict)
        );
        sqlx::query(
            "UPDATE cached_entities SET version = 5, payload = json_set(payload, '$.revision', 5)",
        )
        .execute(&mut database)
        .await
        .unwrap();
        let conflicts = read_rename_conflicts(&mut database).await.unwrap();
        assert!(conflicts[0].can_retry);
        assert_eq!(conflicts[0].current_revision, Some(5));
        assert_eq!(
            resolve_rename(&mut database, blocked, RenameResolution::Discard, Some(3)).await,
            Err(AuthError::SyncConflict)
        );
        resolve_rename(&mut database, blocked, RenameResolution::Retry, Some(5))
            .await
            .unwrap();
        database.close().await.unwrap();
        let mut database = crate::library::profile_db::open_database(&path)
            .await
            .unwrap();
        let operations: Vec<PendingEdit> = sqlx::query_as(
            "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE state = 'pending' ORDER BY local_seq",
        )
        .fetch_all(&mut database)
        .await
        .unwrap();
        assert_eq!(operations.len(), 2);
        let retry = &operations[0];
        assert_eq!(retry.local_seq, 1);
        assert_eq!(retry.id, entity);
        assert_ne!(retry.op_id, blocked.to_string());
        assert_ne!(retry.op_id, latest.to_string());
        assert_eq!(retry.base_version, 5);
        assert_eq!(
            retry.request().unwrap()["payload"],
            json!({"title":"Latest mix","description":"Local notes","cover":cover})
        );
        assert_eq!(operations[1].op_id, item.to_string());
        assert_eq!(operations[1].base_version, 3);
        let mut projection = database.begin().await.unwrap();
        assert_eq!(
            cache::projected_playlist(&mut projection, &entity)
                .await
                .unwrap()
                .title,
            "Latest mix"
        );
        assert_eq!(
            cache::projected_playlist(&mut projection, &entity)
                .await
                .unwrap()
                .cover,
            Some(cover.to_string())
        );
        projection.commit().await.unwrap();

        sqlx::query("UPDATE outbox SET state = 'conflict' WHERE op_id = ?")
            .bind(&retry.op_id)
            .execute(&mut database)
            .await
            .unwrap();
        sqlx::query("DELETE FROM cached_entities")
            .execute(&mut database)
            .await
            .unwrap();
        let conflicts = read_rename_conflicts(&mut database).await.unwrap();
        assert_eq!(conflicts[0].server_title, None);
        assert!(!conflicts[0].can_retry);
        resolve_rename(
            &mut database,
            retry.op_id.parse().unwrap(),
            RenameResolution::Discard,
            None,
        )
        .await
        .unwrap();
        let remaining: Vec<String> = sqlx::query_scalar("SELECT op_id FROM outbox")
            .fetch_all(&mut database)
            .await
            .unwrap();
        assert_eq!(remaining, vec![item.to_string()]);
    });
}

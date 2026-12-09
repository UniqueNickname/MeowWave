use super::*;

#[test]
fn pull_page_updates_cache_and_checkpoint_together() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let mut cache = Cache::open(&directory.path().join("cache.sqlite"))
            .await
            .unwrap();
        let old = row(1, "Old");
        let id = old.entity_id;
        cache.stage(vec![old]).await.unwrap();
        cache.publish("old-cursor").await.unwrap();
        let change = pull::Change {
            seq: 40,
            scope: "catalog".into(),
            kind: "recording".into(),
            entity_id: id,
            version: 2,
            action: "upsert".into(),
            payload: Some(json!({"title":"New"}).as_object().unwrap().clone()),
        };
        let report = pull::Change {
            seq: 41,
            scope: "personal".into(),
            kind: "availability".into(),
            entity_id: id,
            version: 1,
            action: "upsert".into(),
            payload: Some(
                json!({
                    "recording_id": id, "device_id": Uuid::new_v4(),
                    "state": "available", "updated_at": "2026-01-01T00:00:00Z"
                })
                .as_object()
                .unwrap()
                .clone(),
            ),
        };
        let page = [
            pull::Update::from_change(change).unwrap(),
            pull::Update::from_change(report).unwrap(),
        ];
        let availability_count = "SELECT count(*) FROM cached_entities WHERE kind = 'availability'";
        sqlx::query(
            "CREATE TRIGGER reject_cursor BEFORE UPDATE ON sync_state
                     BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(
            pull::apply(&mut cache.database, "old-cursor", "new-cursor", &page).await,
            Err(AuthError::SyncStorageUnavailable)
        );
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(availability_count)
                .fetch_one(&mut cache.database)
                .await
                .unwrap(),
            0
        );
        sqlx::query("DROP TRIGGER reject_cursor")
            .execute(&mut cache.database)
            .await
            .unwrap();
        pull::apply(&mut cache.database, "old-cursor", "new-cursor", &page)
            .await
            .unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("New".to_owned(), "new-cursor".to_owned())
        );
        assert_eq!(
            pull::apply(&mut cache.database, "old-cursor", "replayed-cursor", &page).await,
            Err(AuthError::SyncConflict)
        );
        assert_eq!(
            visible(&mut cache).await,
            ("New".to_owned(), "new-cursor".to_owned())
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(availability_count)
                .fetch_one(&mut cache.database)
                .await
                .unwrap(),
            1
        );
    });
}

#[test]
fn malformed_availability_cannot_enter_the_cache() {
    let recording = Uuid::new_v4();
    let payload = json!({
        "recording_id":recording, "device_id":Uuid::new_v4(), "state":"available",
        "updated_at":"2026-01-01T00:00:00Z"
    });
    for (field, invalid) in [
        ("recording_id", json!(Uuid::new_v4())),
        ("device_id", json!("invalid")),
        ("state", json!("queued")),
        ("updated_at", json!("")),
        ("path", json!("private")),
    ] {
        let mut malformed = payload.clone();
        malformed[field] = invalid;
        assert_eq!(
            upsert_key("availability", recording, 1, malformed.as_object().unwrap()),
            Err(AuthError::UnexpectedResponse)
        );
    }
}

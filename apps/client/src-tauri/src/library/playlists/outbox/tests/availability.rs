use super::*;

#[test]
#[cfg(windows)]
fn availability_conflict_requeues_only_the_fresh_observation_after_restart() {
    use crate::library::availability::{self, FileState};

    async fn enqueue(
        database: &mut SqliteConnection,
        device: Uuid,
        recording: Uuid,
        state: FileState,
    ) -> Result<(), sqlx::Error> {
        let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
        availability::enqueue(&mut transaction, device, recording, state).await?;
        transaction.commit().await
    }

    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = crate::library::profile_db::fixture::create(&path).await;
        let (device, recording, other_device) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let key = format!("{device}/{recording}");
        enqueue(&mut database, device, recording, FileState::Available)
            .await
            .unwrap();
        enqueue(&mut database, device, recording, FileState::Missing)
            .await
            .unwrap();
        enqueue(&mut database, other_device, recording, FileState::Available)
            .await
            .unwrap();
        let first: PendingEdit = sqlx::query_as(
            "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox WHERE local_seq = 1",
        ).fetch_one(&mut database).await.unwrap();
        let receipt = |reporter| Receipt {
            op_id: first.op_id.parse().unwrap(),
            status: ReceiptStatus::Conflict,
            code: None,
            version: Some(5),
            current: json!({"device_id":reporter, "recording_id":recording,
                "state":"missing","updated_at":"2026-01-01T00:00:00Z"})
            .as_object()
            .cloned(),
        };
        assert_eq!(
            apply_receipts(
                &mut database,
                std::slice::from_ref(&first),
                vec![receipt(other_device)]
            )
            .await,
            Err(AuthError::UnexpectedResponse)
        );
        apply_receipts(
            &mut database,
            std::slice::from_ref(&first),
            vec![receipt(device)],
        )
        .await
        .unwrap();
        database.close().await.unwrap();
        let mut database = crate::library::profile_db::open_database(&path)
            .await
            .unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_retry BEFORE INSERT ON outbox
                         BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
        )
        .execute(&mut database)
        .await
        .unwrap();
        assert!(
            enqueue(&mut database, device, recording, FileState::Available)
                .await
                .is_err()
        );
        let before: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(before, 3);
        sqlx::query("DROP TRIGGER reject_retry")
            .execute(&mut database)
            .await
            .unwrap();
        enqueue(&mut database, device, recording, FileState::Available)
            .await
            .unwrap();
        enqueue(&mut database, device, recording, FileState::Available)
            .await
            .unwrap();
        let retry: Vec<PendingEdit> = sqlx::query_as(
            "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE entity_id = ? AND state = 'pending'",
        )
        .bind(&key)
        .fetch_all(&mut database)
        .await
        .unwrap();
        assert_eq!(retry.len(), 1);
        assert_ne!(retry[0].op_id, first.op_id);
        assert!(retry[0].local_seq > 3);
        assert_eq!(retry[0].base_version, 5);
        assert_eq!(retry[0].payload, r#"{"state":"available"}"#);
        let remaining: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox")
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(remaining, 2);
        apply_receipts(
            &mut database,
            &retry,
            vec![Receipt {
                op_id: retry[0].op_id.parse().unwrap(),
                status: ReceiptStatus::Conflict,
                code: None,
                version: Some(0),
                current: None,
            }],
        )
        .await
        .unwrap();
        enqueue(&mut database, device, recording, FileState::Missing)
            .await
            .unwrap();
        let recovered: PendingEdit = sqlx::query_as(
            "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox WHERE entity_id = ?",
        ).bind(&key).fetch_one(&mut database).await.unwrap();
        assert_eq!(recovered.base_version, 0);
        assert_eq!(recovered.payload, r#"{"state":"missing"}"#);
        apply_receipts(
            &mut database,
            std::slice::from_ref(&recovered),
            vec![Receipt {
                op_id: recovered.op_id.parse().unwrap(),
                status: ReceiptStatus::Applied,
                code: None,
                version: Some(1),
                current: json!({"device_id":device,"recording_id":recording,"state":"missing",
                "updated_at":"2026-01-01T00:00:00Z"})
                .as_object()
                .cloned(),
            }],
        )
        .await
        .unwrap();
        enqueue(&mut database, device, recording, FileState::Available)
            .await
            .unwrap();
        let subsequent: PendingEdit = sqlx::query_as(
            "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox
                 WHERE entity_id = ? AND state = 'pending'",
        )
        .bind(&key)
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(subsequent.base_version, 1);
        apply_receipts(
            &mut database,
            std::slice::from_ref(&subsequent),
            vec![Receipt {
                op_id: subsequent.op_id.parse().unwrap(),
                status: ReceiptStatus::Rejected,
                code: None,
                version: None,
                current: None,
            }],
        )
        .await
        .unwrap();
        enqueue(&mut database, device, recording, FileState::Missing)
            .await
            .unwrap();
        let withheld: String = sqlx::query_scalar("SELECT state FROM outbox WHERE op_id = ?")
            .bind(&subsequent.op_id)
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(withheld, "conflict");
    });
}

fn recovery_payload() -> Value {
    json!({
        "state":"available",
        "download":{"provider":"netease","external_key":"42","duration_ms":1000,
        "placement":{"artist_artwork_url":"https://p1.music.126.net/a/123.jpg"}}
    })
}

#[test]
fn rejected_optional_observation_retries_bare_availability_once_with_a_fresh_op_id() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let mut db =
            crate::library::profile_db::fixture::create(&dir.path().join("sync.sqlite")).await;
        let (device, recording, op_id) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let asset = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,relative_path) VALUES (?,?,'track',1,zeroblob(32),1000,1000,'track.m4a')")
            .bind(recording.to_string()).bind(&asset).execute(&mut db).await.unwrap();
        sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload) VALUES (?,'availability',?,5,?)")
            .bind(op_id.to_string()).bind(format!("{device}/{recording}"))
            .bind(recovery_payload().to_string()).execute(&mut db).await.unwrap();
        let next = |op_id| Receipt {
            op_id,
            status: ReceiptStatus::Rejected,
            code: Some("VALIDATION_FAILED".into()),
            version: None,
            current: None,
        };
        let load = "SELECT local_seq, op_id, entity_id, kind, payload, base_version FROM outbox";
        let op = sqlx::query_as::<_, PendingEdit>(load)
            .fetch_one(&mut db)
            .await
            .unwrap();
        apply_receipts(&mut db, std::slice::from_ref(&op), vec![next(op_id)])
            .await
            .unwrap();
        super::super::availability_recovery::recover_legacy(&mut db, device, |id| {
            std::future::ready((id == recording).then(|| asset.clone()))
        })
        .await
        .unwrap();
        let fresh = sqlx::query_as::<_, PendingEdit>(load)
            .fetch_one(&mut db)
            .await
            .unwrap();
        assert_ne!(fresh.op_id, op.op_id);
        assert_eq!(fresh.local_seq, op.local_seq);
        assert_eq!(fresh.base_version, 5);
        assert_eq!(fresh.payload, r#"{"state":"available"}"#);
        let state = "SELECT state FROM outbox";
        assert_eq!(
            sqlx::query_scalar::<_, String>(state)
                .fetch_one(&mut db)
                .await
                .unwrap(),
            "pending"
        );
        apply_receipts(
            &mut db,
            std::slice::from_ref(&fresh),
            vec![next(fresh.op_id.parse().unwrap())],
        )
        .await
        .unwrap();
        super::super::availability_recovery::recover_legacy(&mut db, device, |_| {
            std::future::ready(Some(asset.clone()))
        })
        .await
        .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(state)
                .fetch_one(&mut db)
                .await
                .unwrap(),
            "conflict"
        );
    });
}

#[test]
fn legacy_recovery_leaves_removed_assets_and_other_devices_untouched() {
    tauri::async_runtime::block_on(async {
        let dir = tempfile::tempdir().unwrap();
        let mut db =
            crate::library::profile_db::fixture::create(&dir.path().join("sync.sqlite")).await;
        let (device, other) = (Uuid::new_v4(), Uuid::new_v4());
        let ids = std::array::from_fn::<_, 7, _>(|_| Uuid::new_v4());
        let mut assets = std::collections::BTreeMap::new();
        for (i, recording) in ids.into_iter().enumerate() {
            if i != 1 {
                let asset = Uuid::new_v4().to_string();
                sqlx::query("INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,relative_path) VALUES (?,?, 'track',1,zeroblob(32),1000,1000,?)")
                    .bind(recording.to_string()).bind(&asset).bind(format!("{i}.m4a"))
                    .execute(&mut db).await.unwrap();
                if i != 5 {
                    assets.insert(recording, asset);
                }
            }
            let device = if i == 2 { other } else { device };
            let key = format!("{device}/{recording}");
            sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload,state,conflict_revision) VALUES (?,'availability',?,0,?,'conflict',?)")
                .bind(Uuid::new_v4().to_string()).bind(&key).bind(recovery_payload().to_string()).bind((i == 3).then_some(3_i64))
                .execute(&mut db).await.unwrap();
            if i == 4 {
                sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload,state) VALUES (?,'availability',?,0,'{\"state\":\"removed\"}','pending')")
                    .bind(Uuid::new_v4().to_string()).bind(&key).execute(&mut db).await.unwrap();
            }
            if i == 6 {
                sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload,state) VALUES (?,'availability',?,0,?,'conflict')")
                    .bind(Uuid::new_v4().to_string()).bind(&key).bind(recovery_payload().to_string())
                    .execute(&mut db).await.unwrap();
            }
        }
        for _ in 0..2 {
            super::super::availability_recovery::recover_legacy(&mut db, device, |recording| {
                std::future::ready(assets.get(&recording).cloned())
            })
            .await
            .unwrap();
        }
        assert_eq!(
            sqlx::query_scalar::<_, String>("SELECT entity_id FROM outbox WHERE state='pending' AND json_extract(payload,'$.state')='available'")
                .fetch_all(&mut db).await.unwrap(),
            vec![format!("{device}/{}", ids[0])]
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM outbox WHERE state='conflict'")
                .fetch_one(&mut db)
                .await
                .unwrap(),
            7
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM managed_audio")
                .fetch_one(&mut db)
                .await
                .unwrap(),
            6
        );
    });
}

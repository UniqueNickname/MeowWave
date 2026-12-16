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
        let mut database = open_database(&path).await.unwrap();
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
        let mut database = open_database(&path).await.unwrap();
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

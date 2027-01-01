use super::*;

#[test]
fn invalid_receipt_rolls_back_the_batch() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let mut database =
            crate::library::profile_db::fixture::create(&directory.path().join("sync.sqlite"))
                .await;
        let mut batch = Vec::new();
        let (device, recording) = (Uuid::new_v4(), Uuid::new_v4());
        for (local_seq, kind, id, payload) in [
            (
                1,
                "playlist_item",
                Uuid::new_v4().to_string(),
                json!({"action":"remove","item_id":Uuid::new_v4()}),
            ),
            (
                2,
                "availability",
                format!("{device}/{recording}"),
                json!({"state":"available"}),
            ),
        ] {
            let op = PendingEdit {
                local_seq,
                op_id: Uuid::new_v4().to_string(),
                id,
                kind: kind.into(),
                payload: payload.to_string(),
                base_version: 1,
            };
            sqlx::query(
                "INSERT INTO outbox (local_seq, op_id, kind, entity_id, base_version, payload)
                         VALUES (?, ?, ?, ?, ?, ?)",
            )
            .bind(op.local_seq)
            .bind(&op.op_id)
            .bind(&op.kind)
            .bind(&op.id)
            .bind(op.base_version)
            .bind(&op.payload)
            .execute(&mut database)
            .await
            .unwrap();
            batch.push(op);
        }
        let receipts = vec![
            Receipt {
                op_id: Uuid::parse_str(&batch[0].op_id).unwrap(),
                status: ReceiptStatus::Applied,
                code: None,
                version: Some(2),
                current: None,
            },
            Receipt {
                op_id: Uuid::parse_str(&batch[1].op_id).unwrap(),
                status: ReceiptStatus::Applied,
                code: None,
                version: Some(2),
                current: json!({"recording_id":recording,"device_id":Uuid::new_v4(),
                    "state":"available","updated_at":"2026-01-01T00:00:00Z"})
                .as_object()
                .cloned(),
            },
        ];
        assert_eq!(
            apply_receipts(&mut database, &batch, receipts).await,
            Err(AuthError::UnexpectedResponse)
        );
        let pending: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM outbox WHERE state = 'pending' AND confirmed_revision IS NULL",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(pending, 2);
    });
}

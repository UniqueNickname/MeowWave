use super::*;

#[tokio::test]
async fn explicit_audio_and_device_opt_in_survive_replay_without_conflating_reasons() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, profile) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = profile["access_token"].as_str().unwrap();
    let owner: String = sqlx::query_scalar("SELECT user_id FROM devices WHERE id=?")
        .bind(device.to_string())
        .fetch_one(&database)
        .await
        .unwrap();
    let [auto, manual] = std::array::from_fn(|_| Uuid::new_v4());
    for track in [auto, manual] {
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                     VALUES (?,'Track','track','original',0,1)",
        )
        .bind(track.to_string())
        .execute(&database)
        .await
        .unwrap();
        sqlx::query("INSERT INTO likes VALUES (?,?,1,1,1)")
            .bind(&owner)
            .bind(track.to_string())
            .execute(&database)
            .await
            .unwrap();
    }
    let op = |seq, entity: Uuid, payload| {
        json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"storage_audio",
                     "entity_id":entity,"base_version":0,"payload":payload}]})
    };
    let queued = || async {
        sqlx::query_scalar::<_, String>(
            "SELECT recording_id FROM storage_jobs WHERE status='queued'
                                       AND kind='resolve' ORDER BY recording_id",
        )
        .fetch_all(&database)
        .await
        .unwrap()
    };
    let (_, result) = sync_push(
        &router,
        token,
        &op(1, auto, json!({"action":"liked","generation":1})),
    )
    .await;
    assert_eq!(result["receipts"][0]["status"], "duplicate");
    assert!(queued().await.is_empty());
    let foreign = op(
        2,
        Uuid::new_v4(),
        json!({"action":"policy","enabled":true,"generation":1}),
    );
    let (_, result) = sync_push(&router, token, &foreign).await;
    assert_eq!(result["receipts"][0]["status"], "rejected");
    let enabled = op(
        3,
        device,
        json!({"action":"policy","enabled":true,"generation":1}),
    );
    let automatic = op(4, auto, json!({"action":"liked","generation":1}));
    let explicit = op(5, manual, json!({"action":"explicit"}));
    for event in [&enabled, &automatic, &explicit] {
        let (_, result) = sync_push(&router, token, event).await;
        assert_eq!(result["receipts"][0]["status"], "applied");
    }
    assert_eq!(queued().await.len(), 2);
    let (_, result) = sync_push(
        &router,
        token,
        &op(
            6,
            device,
            json!({"action":"policy","enabled":false,"generation":2}),
        ),
    )
    .await;
    assert_eq!(result["receipts"][0]["status"], "applied");
    for event in [&enabled, &automatic, &explicit] {
        let (_, result) = sync_push(&router, token, event).await;
        assert_eq!(result["receipts"][0]["status"], "duplicate");
    }
    assert_eq!(queued().await, [manual.to_string()]);
    let enabled_again = op(
        7,
        device,
        json!({"action":"policy","enabled":true,"generation":3}),
    );
    let stale = op(8, auto, json!({"action":"liked","generation":1}));
    for event in [&enabled_again, &stale] {
        sync_push(&router, token, event).await;
    }
    assert_eq!(queued().await, [manual.to_string()]);
    sync_push(
        &router,
        token,
        &op(9, auto, json!({"action":"liked","generation":3})),
    )
    .await;
    assert_eq!(queued().await.len(), 2);
    let other = Uuid::new_v4();
    let (_, second) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, other).await;
    let second = second["access_token"].as_str().unwrap();
    for event in [
        op(
            1,
            other,
            json!({"action":"policy","enabled":true,"generation":1}),
        ),
        op(2, auto, json!({"action":"liked","generation":1})),
    ] {
        let (_, reply) = sync_push(&router, second, &event).await;
        assert_eq!(reply["receipts"][0]["status"], "applied");
    }
    sync_push(
        &router,
        token,
        &op(
            10,
            device,
            json!({"action":"policy","enabled":false,"generation":4}),
        ),
    )
    .await;
    assert_eq!(queued().await.len(), 2);
    sync_push(
        &router,
        second,
        &op(
            3,
            other,
            json!({"action":"policy","enabled":false,"generation":2}),
        ),
    )
    .await;
    assert_eq!(queued().await, [manual.to_string()]);
}

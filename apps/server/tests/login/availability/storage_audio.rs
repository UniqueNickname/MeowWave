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

#[tokio::test]
async fn unified_priority_scale_marks_manual_and_import_jobs_and_deduplicates_requests() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, profile) = login(&router, "127.0.0.1:1234", "Владелец", PASSWORD, device).await;
    let token = profile["access_token"].as_str().unwrap();
    let [manual, imported] = std::array::from_fn(|_| Uuid::new_v4());
    for track in [manual, imported] {
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             VALUES (?,'Track','track','original',0,1)",
        )
        .bind(track.to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    let op = |seq, entity: Uuid, payload| {
        json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"storage_audio",
                 "entity_id":entity,"base_version":0,"payload":payload}]})
    };
    let db = &database;
    let priority_of = |track: Uuid| async move {
        sqlx::query_scalar::<_, i64>(
            "SELECT priority FROM storage_jobs WHERE recording_id=?1
             AND status IN ('queued','running','retry')",
        )
        .bind(track.to_string())
        .fetch_one(db)
        .await
        .unwrap()
    };
    let (_, first) = sync_push(&router, token, &op(1, manual, json!({"action":"explicit"}))).await;
    assert_eq!(first["receipts"][0]["status"], "applied");
    assert_eq!(priority_of(manual).await, 60);
    // A repeated deliberate request keeps the single queued job (dedup).
    let (_, again) = sync_push(&router, token, &op(2, manual, json!({"action":"explicit"}))).await;
    assert_eq!(again["receipts"][0]["status"], "duplicate");
    let active: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_jobs WHERE recording_id=?1
         AND status IN ('queued','running','retry')",
    )
    .bind(manual.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(active, 1);
    let (_, imported_reply) = sync_push(
        &router,
        token,
        &op(
            3,
            imported,
            json!({"action":"local_import","digest":"a".repeat(64)}),
        ),
    )
    .await;
    assert_eq!(imported_reply["receipts"][0]["status"], "applied");
    assert_eq!(priority_of(imported).await, 40);
    // Without a verified ready asset there is no baseline to improve on.
    let (_, reply) = sync_push(
        &router,
        token,
        &op(4, manual, json!({"action":"improve_quality"})),
    )
    .await;
    assert_eq!(reply["receipts"][0]["status"], "conflict");
}

#[tokio::test]
async fn android_storage_is_read_only_without_population_or_upload_intents() {
    use axum::{
        body::{to_bytes, Body},
        extract::ConnectInfo,
        http::{header, Request},
    };
    use std::net::SocketAddr;
    use tower::ServiceExt;
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let track = Uuid::new_v4();
    let response = router
        .clone()
        .oneshot(
            Request::post("/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                .body(Body::from(
                    json!({"username":"Владелец","password":PASSWORD,
          "device":{"id":device,"name":"Android read-only","platform":"android",
          "installation_id":Uuid::new_v4()}})
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let account: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    let token = account["access_token"].as_str().unwrap();
    let device_id: String = sqlx::query_scalar("SELECT id FROM devices WHERE platform='android'")
        .fetch_one(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision) VALUES (?,'Track','track','original',0,1)")
        .bind(track.to_string()).execute(&database).await.unwrap();
    let (status, _) = set_like(&router, token, track, Uuid::new_v4(), true, 0).await;
    assert_eq!(status, StatusCode::OK);
    for (index, (entity, payload)) in [
        (
            device_id,
            json!({"action":"policy","enabled":true,"generation":1}),
        ),
        (track.to_string(), json!({"action":"liked","generation":1})),
        (track.to_string(), json!({"action":"explicit"})),
        (
            track.to_string(),
            json!({"action":"local_import","digest":"a".repeat(64)}),
        ),
        (
            track.to_string(),
            json!({"action":"quality_upgrade","digest":"b".repeat(64)}),
        ),
        (track.to_string(), json!({"action":"improve_quality"})),
    ]
    .into_iter()
    .enumerate()
    {
        let body = json!({"operations":[{"op_id":Uuid::new_v4(),"local_seq":index+1,"kind":"storage_audio",
          "entity_id":entity,"base_version":0,"payload":payload}]});
        let (status, result) = sync_push(&router, token, &body).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(result["receipts"][0]["status"], "rejected");
        assert_eq!(result["receipts"][0]["code"], "AUTH_FORBIDDEN");
    }
    for query in [
        "SELECT count(*) FROM storage_manual_requests",
        "SELECT count(*) FROM storage_liked_policy",
        "SELECT count(*) FROM storage_liked_requests",
        "SELECT count(*) FROM storage_local_import_uploads",
        "SELECT count(*) FROM storage_jobs",
    ] {
        let count: i64 = sqlx::query_scalar(query)
            .fetch_one(&database)
            .await
            .unwrap();
        assert_eq!(count, 0, "unexpected mobile side effect: {query}");
    }
    // Availability reports and personal likes are still allowed.
    let (_,result)=sync_push(&router,token,&json!({"operations":[{"op_id":Uuid::new_v4(),
        "local_seq":7,"kind":"availability","entity_id":track,"base_version":0,"payload":{"state":"available"}}]})).await;
    assert_eq!(result["receipts"][0]["status"], "applied");
    let (_, pc) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let (_,result)=sync_push(&router,pc["access_token"].as_str().unwrap(),&json!({"operations":[{
        "op_id":Uuid::new_v4(),"local_seq":1,"kind":"storage_audio","entity_id":track,"base_version":0,"payload":{"action":"explicit"}}]})).await;
    assert_eq!(result["receipts"][0]["status"], "applied");
    let requests: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_manual_requests")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(requests, 1);

    // Reproduce a DB upgraded from the intermediate client: only its
    // mobile opt-in is deactivated, not the PC or shared manual request.
    sqlx::query("INSERT INTO storage_liked_policy(user_id,device_id,generation,enabled) SELECT user_id,id,1,1 FROM devices")
        .execute(&database).await.unwrap();
    sqlx::raw_sql(include_str!(
        "../../../migrations/0157_mobile_storage_read_only.sql"
    ))
    .execute(&database)
    .await
    .unwrap();
    let flags:Vec<(String,bool)>=sqlx::query_as("SELECT d.platform,p.enabled FROM storage_liked_policy p JOIN devices d ON d.id=p.device_id ORDER BY d.platform")
        .fetch_all(&database).await.unwrap();
    assert_eq!(
        flags,
        vec![("android".into(), false), ("windows".into(), true)]
    );
    let requests: i64 = sqlx::query_scalar("SELECT count(*) FROM storage_manual_requests")
        .fetch_one(&database)
        .await
        .unwrap();
    assert_eq!(requests, 1);
}

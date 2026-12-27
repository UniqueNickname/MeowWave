use super::*;

const ADMIN: &str = "/v1/admin/source-policy";
const DEVICE: &str = "/v1/source-policy";

fn update() -> Value {
    json!({
        "version": 1,
        "rules": [
            {"operation":"playback", "source":"youtube", "enabled":false, "priority":50},
            {"operation":"download", "source":"soundcloud", "enabled":true, "priority":3}
        ]
    })
}

fn rule<'a>(snapshot: &'a Value, operation: &str, source: &str) -> &'a Value {
    snapshot["rules"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["operation"] == operation && r["source"] == source)
        .unwrap()
}

#[tokio::test]
async fn central_source_policy_authorization_revision_replay_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let (db, app) = setup(dir.path()).await;
    let owner = owner_token(&app).await;
    create_user(&app, &owner, "Слушатель").await;
    let regular = login(&app, "Слушатель", "a replacement synthetic password").await;
    let regular = regular["access_token"].as_str().unwrap();
    assert_eq!(
        call_key(&app, Method::GET, DEVICE, None, None, None)
            .await
            .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call_key(&app, Method::GET, ADMIN, Some(regular), None, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            ADMIN,
            Some(regular),
            Some(Uuid::new_v4()),
            Some(&update())
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let (status, first) = call_key(&app, Method::GET, DEVICE, Some(regular), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(first["version"], 1);
    assert_eq!(rule(&first, "playback", "youtube")["enabled"], true);

    let key = Uuid::new_v4();
    let (status, written) = call_key(
        &app,
        Method::PUT,
        ADMIN,
        Some(&owner),
        Some(key),
        Some(&update()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(written, json!({"version":2}));
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            ADMIN,
            Some(&owner),
            Some(key),
            Some(&update())
        )
        .await,
        (StatusCode::OK, written.clone())
    );
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            ADMIN,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&update())
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let still_invalid = json!({
        "version": 2,
        "rules": [{"operation":"download", "source":"deezer", "enabled":true, "priority":0}]
    });
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            ADMIN,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&still_invalid)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let (status, current) = call_key(&app, Method::GET, DEVICE, Some(regular), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(current["version"], 2);
    assert_eq!(rule(&current, "playback", "youtube")["enabled"], false);
    assert_eq!(rule(&current, "download", "youtube")["enabled"], true);
    assert_eq!(rule(&current, "download", "soundcloud")["priority"], 3);
    assert!(current.get("registry").is_none());
    let (_, admin) = call_key(&app, Method::GET, ADMIN, Some(&owner), None, None).await;
    assert_eq!(admin["version"], 2);
    assert!(admin["registry"]
        .as_array()
        .unwrap()
        .iter()
        .all(|entry| entry.as_object().unwrap().keys().all(|key| [
            "id",
            "admissions",
            "declared_domains"
        ]
        .contains(&key.as_str()))));

    let audits: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT action,target_id,outcome FROM audit_log WHERE target_kind='source_policy'",
    )
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        audits,
        vec![(
            "update_source_policy".into(),
            "global".into(),
            "success".into()
        )]
    );
    drop(app);
    drop(db);
    let db = open_database(&dir.path().join("server.sqlite"))
        .await
        .unwrap();
    let reopened = auth_router(db.clone(), &dir.path().join("test-signing-key"))
        .await
        .unwrap();
    let reopened = super::desktop_fixture::with_operator(reopened, db);
    let owner = owner_token(&reopened).await;
    let (status, persisted) =
        call_key(&reopened, Method::GET, DEVICE, Some(&owner), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(persisted, current);
}

#[tokio::test]
async fn storage_admission_changes_fence_old_acquisition_policy_once() {
    let dir = tempfile::tempdir().unwrap();
    let (db, app) = setup(dir.path()).await;
    let owner = owner_token(&app).await;
    let current = || async {
        sqlx::query_scalar::<_, i64>("SELECT revision FROM storage_policy WHERE singleton = 1")
            .fetch_one(&db)
            .await
            .unwrap()
    };
    let initial = current().await;
    let playback_only = json!({"version":1,"rules":[
        {"operation":"playback","source":"youtube","enabled":false,"priority":50}
    ]});
    let (status, reply) = call_key(
        &app,
        Method::PUT,
        ADMIN,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&playback_only),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{reply}");
    assert_eq!(
        current().await,
        initial,
        "Windows-only changes do not fence Storage"
    );

    let disabled_download = json!({"version":2,"rules":[
        {"operation":"playback","source":"youtube","enabled":false,"priority":50},
        {"operation":"download","source":"youtube","enabled":false,"priority":50}
    ]});
    let key = Uuid::new_v4();
    for _ in 0..2 {
        let (status, reply) = call_key(
            &app,
            Method::PUT,
            ADMIN,
            Some(&owner),
            Some(key),
            Some(&disabled_download),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{reply}");
        assert_eq!(
            current().await,
            initial + 1,
            "Storage must not keep using an old download policy"
        );
    }
}

#[tokio::test]
async fn central_source_policy_validates_ordered_hitmos_hosts() {
    let dir = tempfile::tempdir().unwrap();
    let (db, app) = setup(dir.path()).await;
    let owner = owner_token(&app).await;
    let (_, original) = call_key(&app, Method::GET, ADMIN, Some(&owner), None, None).await;
    let hosts = &original["hitmos_hosts"];
    let mut body = update();
    for invalid in [
        json!(["localhost"]),
        json!([hosts[0], hosts[0]]),
        json!(["https://127.0.0.1/"]),
    ] {
        body["hitmos_mirrors"] = invalid;
        let (status, _) = call_key(
            &app,
            Method::PUT,
            ADMIN,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&body),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    body["hitmos_mirrors"] = json!([hosts[2], hosts[0]]);
    let (status, _) = call_key(
        &app,
        Method::PUT,
        ADMIN,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&body),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, saved) = call_key(&app, Method::GET, ADMIN, Some(&owner), None, None).await;
    assert_eq!(saved["hitmos_mirrors"], body["hitmos_mirrors"]);
    let mut connection = db.acquire().await.unwrap();
    let json: String =
        sqlx::query_scalar("SELECT hitmos_mirrors FROM central_source_policy WHERE id=1")
            .fetch_one(&mut *connection)
            .await
            .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&json).unwrap(),
        body["hitmos_mirrors"]
    );
}

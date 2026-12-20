use super::*;

const HISTORY: &str = "/v1/admin/recommendation-diagnostics/history";
const TUNING: &str = "/v1/admin/recommendation-diagnostics/tuning";
const PREVIEW: &str = "/v1/admin/recommendation-diagnostics/tuning/preview";

#[tokio::test]
async fn diagnostics_and_mutations_enforce_admin_access_on_direct_requests() {
    let home = tempfile::tempdir().unwrap();
    let (_, router) = setup(home.path()).await;
    let owner = owner_token(&router).await;
    create_user(&router, &owner, "Listener").await;
    let member = login(&router, "Listener", "a replacement synthetic password").await;
    let body = json!({"reset": true, "version": 0});
    for (method, path, input) in [
        (Method::GET, HISTORY, None),
        (Method::GET, TUNING, None),
        (Method::POST, PREVIEW, Some(&body)),
        (Method::PUT, TUNING, Some(&body)),
    ] {
        for (token, expected) in [
            (None, StatusCode::UNAUTHORIZED),
            (member["access_token"].as_str(), StatusCode::FORBIDDEN),
        ] {
            let (status, _) = call_key(
                &router,
                method.clone(),
                path,
                token,
                Some(Uuid::new_v4()),
                input,
            )
            .await;
            assert_eq!(status, expected, "{method} {path}");
        }
    }
}

#[tokio::test]
async fn tuning_preview_validation_replay_and_reset_do_not_publish_a_snapshot() {
    let home = tempfile::tempdir().unwrap();
    let (db, router) = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let token = Some(owner.as_str());
    let (status, initial) = call_key(&router, Method::GET, TUNING, token, None, None).await;
    assert_eq!(status, StatusCode::OK);
    let mut config = initial["defaults"].clone();
    config["daily"]["novelty_percent"] = json!(116);
    let change = json!({"version":0, "config":config});
    let (status, preview) =
        call_key(&router, Method::POST, PREVIEW, token, None, Some(&change)).await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["config"], config);
    assert_eq!(
        call_key(&router, Method::GET, TUNING, token, None, None)
            .await
            .1,
        initial
    );

    let mut invalid = change.clone();
    invalid["config"]["daily_tag_match_percent"] = json!(7);
    let (status, _) = call_key(
        &router,
        Method::PUT,
        TUNING,
        token,
        Some(Uuid::new_v4()),
        Some(&invalid),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    let key = Uuid::new_v4();
    for _ in 0..2 {
        assert_eq!(
            call_key(
                &router,
                Method::PUT,
                TUNING,
                token,
                Some(key),
                Some(&change)
            )
            .await,
            (StatusCode::OK, json!({"version":1})),
        );
    }
    let saved = call_key(&router, Method::GET, TUNING, token, None, None)
        .await
        .1;
    assert_eq!(saved["config"], config);
    for (method, path) in [(Method::PUT, TUNING), (Method::POST, PREVIEW)] {
        let (status, _) = call_key(
            &router,
            method,
            path,
            token,
            Some(Uuid::new_v4()),
            Some(&change),
        )
        .await;
        assert_eq!(status, StatusCode::CONFLICT);
    }

    let reset = json!({"version":1, "reset":true});
    assert_eq!(
        call_key(
            &router,
            Method::PUT,
            TUNING,
            token,
            Some(Uuid::new_v4()),
            Some(&reset)
        )
        .await,
        (StatusCode::OK, json!({"version":2})),
    );
    let restored = call_key(&router, Method::GET, TUNING, token, None, None)
        .await
        .1;
    assert_eq!(restored["config"], initial["defaults"]);
    let snapshots: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM recommendation_runs")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(snapshots, 0);
}

#[tokio::test]
async fn history_is_owner_scoped_and_cursor_cannot_be_reused_across_admins() {
    let home = tempfile::tempdir().unwrap();
    let (db, router) = setup(home.path()).await;
    let owner = owner_token(&router).await;
    let owner_id: String = sqlx::query_scalar("SELECT id FROM users WHERE role='admin'")
        .fetch_one(&db)
        .await
        .unwrap();
    let second_id = create_user(&router, &owner, "Second listener").await;
    sqlx::query("UPDATE users SET role='admin' WHERE id=?")
        .bind(&second_id)
        .execute(&db)
        .await
        .unwrap();
    let second = login(
        &router,
        "Second listener",
        "a replacement synthetic password",
    )
    .await;
    let owner = Some(owner.as_str());
    let second = second["access_token"].as_str();

    for (id, account, revision) in [
        ("internal-job-one", &owner_id, 1),
        ("internal-job-two", &owner_id, 2),
        ("internal-job-three", &second_id, 99),
    ] {
        sqlx::query(
            "INSERT INTO recommendation_job_history
              (job_id,fence,owner,kind,revision,attempt,outcome,scheduled_ms,queued_ms,start_ms,finish_ms)
             VALUES (?,1,?,'daily_mix',?,1,'succeeded',50,100,130,190)",
        )
        .bind(id)
        .bind(account)
        .bind(revision)
        .execute(&db)
        .await
        .unwrap();
    }

    let first = format!("{HISTORY}?limit=1");
    let (status, data) = call_key(&router, Method::GET, &first, owner, None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["items"][0]["revision"], 2);
    assert_eq!(data["items"][0]["wall_ms"], 60);
    assert_eq!(data["items"][0]["queue_wait_ms"], 30);
    assert_eq!(data["has_more"], true);
    assert!(data["items"][0].get("job_id").is_none());
    assert!(data["items"][0].get("owner").is_none());

    let cursor = data["next_cursor"].as_str().unwrap();
    let page = format!("{HISTORY}?limit=1&cursor={cursor}");
    let (status, next) = call_key(&router, Method::GET, &page, owner, None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(next["items"][0]["revision"], 1);
    assert_eq!(next["has_more"], false);
    let (status, _) = call_key(&router, Method::GET, &page, second, None, None).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    let (status, own) = call_key(&router, Method::GET, HISTORY, second, None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own["items"].as_array().unwrap().len(), 1);
    assert_eq!(own["items"][0]["revision"], 99);
}

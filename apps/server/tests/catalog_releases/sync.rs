use super::*;

#[tokio::test]
async fn release_snapshot_is_opt_in_and_cursor_scoped() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();
    let request = Request::post("/v1/sync/snapshots?include_releases=true")
        .header(header::AUTHORIZATION, format!("Bearer {token}"))
        .header("Idempotency-Key", Uuid::new_v4().to_string())
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
        .body(Body::empty())
        .unwrap();
    let response = router.clone().oneshot(request).await.unwrap();
    assert_eq!(response.status(), StatusCode::CREATED);
    let body: Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 1024 * 1024).await.unwrap())
            .unwrap();
    let cursor = body["snapshot_cursor"].as_str().unwrap();
    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/sync/snapshots/{}", body["id"].as_str().unwrap()),
        Some(token),
    )
    .await;
    let release = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .find(|row| row["kind"] == "release" && row["entity_id"] == RELEASE_ONE)
        .unwrap();
    assert_eq!(release["payload"]["release"]["id"], RELEASE_ONE);
    assert_eq!(release["payload"]["tracks"].as_array().unwrap().len(), 3);
    assert_eq!(release["payload"]["tracks"][2]["disc"], 2);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("/v1/sync/pull?cursor={cursor}"),
            Some(token)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    sqlx::query(
        "INSERT INTO change_log (scope,kind,entity_key,version,payload,operation,created_at)
        VALUES ('catalog','release',?,2,'{}','upsert',1)",
    )
    .bind(RELEASE_ONE)
    .execute(&database)
    .await
    .unwrap();
    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/sync/pull?include_releases=true&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(page["items"][0]["kind"], "release");
    let (_, legacy) = protected(&router, Method::GET, "/v1/sync/pull", Some(token)).await;
    assert!(!legacy["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|row| row["kind"] == "release"));
}

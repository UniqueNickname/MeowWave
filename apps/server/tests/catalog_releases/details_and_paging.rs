use super::*;

#[tokio::test]
async fn artist_and_release_details_follow_the_published_contract() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, artist) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(artist["id"], ARTIST_A);
    assert_eq!(artist["name"], "Aria");
    assert_eq!(artist["country"], "RU");
    assert_eq!(artist["alias_names"], json!(["Ария"]));
    let (status, error) = protected(
        &router,
        Method::GET,
        "/v1/catalog/artists/not-a-uuid",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    assert!(error["request_id"].is_string());
    let (status, unknown) = protected(
        &router,
        Method::GET,
        "/v1/catalog/artists/9f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e99",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(unknown["code"], "ARTIST_NOT_FOUND");

    let (status, release) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(release["id"], RELEASE_ONE);
    assert_eq!(release["group_id"], GROUP_ONE);
    assert_eq!(release["type"], "album");
    assert_eq!(release["release_date"], "2020-01-01");
    assert_eq!(release["date_precision"], "day");
    assert_eq!(release["cover_ref"], "cover-one");
    assert_eq!(ids(&release["artists"]), [ARTIST_A, ARTIST_B]);
    assert_eq!(release["artists"][0]["name"], "Aria");

    let (status, reissue) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_THREE}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(reissue["type"], "single");
    assert!(!reissue.as_object().unwrap().contains_key("cover_ref"));
    assert!(!reissue.as_object().unwrap().contains_key("territory"));

    let (status, unknown) = protected(
        &router,
        Method::GET,
        "/v1/catalog/releases/9f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e99",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(unknown["code"], "RELEASE_NOT_FOUND");

    let (status, recordings) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&recordings["items"]), [RECORDING_ONE, RECORDING_TWO]);
    assert_eq!(recordings["has_more"], false);
    assert!(!recordings.as_object().unwrap().contains_key("next_cursor"));
    assert_eq!(
        recordings["items"][0]["artists"][0]["id"],
        Value::String(ARTIST_A.to_string())
    );
    database.close().await;
}

#[tokio::test]
async fn artist_releases_and_release_recordings_walk_keyset_pages() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RELEASE_ONE]);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=1&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RELEASE_TWO]);
    assert_eq!(page["has_more"], false);

    let (status, artist_b) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_B}/releases"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        ids(&artist_b["items"]),
        [RELEASE_ONE, RELEASE_THREE, RELEASE_TWO]
    );

    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings?limit=1"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RECORDING_ONE]);
    assert_eq!(page["items"][0]["disc"], 1);
    assert_eq!(page["items"][0]["position"], 1);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings?limit=1&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RECORDING_TWO]);
    assert_eq!(page["has_more"], false);

    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=0"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("/v1/catalog/releases/{RELEASE_ONE}"),
            None,
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    database.close().await;
}

#[tokio::test]
async fn cursors_never_cross_entities_or_users() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_ONE}/recordings?limit=1"),
        Some(token),
    )
    .await;
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/releases/{RELEASE_TWO}/recordings?cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let (_, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?limit=1"),
        Some(token),
    )
    .await;
    let release_cursor = page["next_cursor"].as_str().unwrap();
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_B}/releases?cursor={release_cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    let other = Uuid::new_v4();
    sqlx::query("INSERT INTO users SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(other.to_string())
        .execute(&database)
        .await
        .unwrap();
    let (_, outsider) = login(&router, "Bob", PASSWORD, Uuid::new_v4()).await;
    let outsider_token = outsider["access_token"].as_str().unwrap();
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases?cursor={release_cursor}"),
        Some(outsider_token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");
    database.close().await;
}

#[tokio::test]
async fn archived_releases_disappear_from_artist_release_pages() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    sqlx::query(
        "INSERT INTO admin_catalog_entities(kind, entity_id, revision, created_manually, archived_at, updated_at, updated_by)
         VALUES ('release', ?1, 1, 0, 1, 1, NULL)",
    )
    .bind(RELEASE_TWO)
    .execute(&database)
    .await
    .unwrap();

    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_A}/releases"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&page["items"]), [RELEASE_ONE]);

    let (status, artist_b) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/artists/{ARTIST_B}/releases"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ids(&artist_b["items"]), [RELEASE_ONE, RELEASE_THREE]);
    database.close().await;
}

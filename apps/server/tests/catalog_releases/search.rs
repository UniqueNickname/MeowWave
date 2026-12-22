use super::*;

#[tokio::test]
async fn search_returns_release_cards_for_group_names_credits_and_aliases() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();

    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=album&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let items = page["items"].as_array().unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0]["kind"], "release");
    assert_eq!(items[0]["release"]["id"], RELEASE_ONE);
    assert_eq!(items[0]["release"]["group_id"], GROUP_ONE);
    assert_eq!(items[0]["release"]["type"], "album");
    assert_eq!(items[0]["release"]["date_precision"], "day");
    assert_eq!(ids(&items[0]["release"]["artists"]), [ARTIST_A, ARTIST_B]);
    assert_eq!(page["has_more"], false);
    assert!(!page.as_object().unwrap().contains_key("next_cursor"));

    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=single&kind=release&limit=1",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_TWO);
    assert_eq!(page["has_more"], true);
    let cursor = page["next_cursor"].as_str().unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/search?q=single&kind=release&limit=1&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_THREE);
    assert_eq!(page["has_more"], false);
    let (status, error) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/search?q=single&kind=recording&cursor={cursor}"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(error["code"], "VALIDATION_FAILED");

    // Алиас группы релизов и алиас отдельного издания.
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=%D0%B0%D0%BB%D1%8C%D0%B1%D0%BE%D0%BC&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_ONE);
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=reissue&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_THREE);

    // Смешанный запрос: исполнитель, записи и издания по кредитам треков.
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=aria",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let kinds: Vec<&str> = page["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(
        kinds,
        ["artist", "recording", "recording", "release", "release"]
    );
    assert_eq!(page["items"][0]["artist"]["id"], ARTIST_A);
    assert_eq!(page["items"][3]["release"]["id"], RELEASE_ONE);
    assert_eq!(page["items"][4]["release"]["id"], RELEASE_TWO);

    // Переименование группы переиндексирует её издания.
    sqlx::query("UPDATE release_groups SET sort_key = 'renamed one' WHERE id = ?")
        .bind(GROUP_ONE)
        .execute(&database)
        .await
        .unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=renamed&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["release"]["id"], RELEASE_ONE);
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=album&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page["items"].as_array().unwrap().is_empty());

    // Новое издание и его алиас попадают в индекс без ручного обновления.
    let new_release = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO releases (id, group_id, title, release_date, date_precision, territory, cover_ref, revision)
         VALUES (?, ?, 'Extra Cut', NULL, 'unknown', NULL, NULL, 1)",
    )
    .bind(&new_release)
    .bind(GROUP_ONE)
    .execute(&database)
    .await
    .unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/search?q={new_release}&kind=release"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(page["items"].as_array().unwrap().is_empty());

    // Explicit canonical ID lookup does not change the regular text search.
    let (status, page) = protected(
        &router,
        Method::GET,
        &format!("/v1/catalog/search?q={new_release}&kind=release&exact=true"),
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"][0]["release"]["id"], new_release);

    sqlx::query(
        "INSERT INTO names (id, kind, entity_id, value, search_key, language, name_kind, origin)
         VALUES (?, 'release', ?, 'Extra Cut', 'extra cut', NULL, 'alias', 'seed')",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(&new_release)
    .execute(&database)
    .await
    .unwrap();
    let (status, page) = protected(
        &router,
        Method::GET,
        "/v1/catalog/search?q=extra&kind=release",
        Some(token),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["items"].as_array().unwrap().len(), 1);
    assert_eq!(page["items"][0]["release"]["id"], new_release);
    database.close().await;
}

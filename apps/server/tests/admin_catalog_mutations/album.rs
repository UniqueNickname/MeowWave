use super::*;

#[tokio::test]
async fn album_group_and_edition_commit_atomically_and_replay() {
    let folder = tempfile::tempdir().unwrap();
    let (db, app, admin) = setup(folder.path()).await;
    let artist_a = create(&app, &admin, artist("Twin")).await;
    let artist_b = create(&app, &admin, artist("Twin")).await;
    let track = create(
        &app,
        &admin,
        json!({
            "kind":"recording","title":"Track","version_kind":"original",
            "credits":[{"artist_id":artist_a["id"],"role":"primary"}]
        }),
    )
    .await;
    let other = create(
        &app,
        &admin,
        json!({
            "kind":"recording","title":"Track","version_kind":"original",
            "credits":[{"artist_id":artist_b["id"],"role":"primary"}]
        }),
    )
    .await;
    let mut command = json!({
        "operation":"save_album",
        "group":{"kind":"release_group","title":"Collected works","release_type":"compilation","first_date":"2023","aliases":["Collection"]},
        "edition":{"title":"Collected works: Deluxe","release_date":"2024-02",
            "details":{"label":"Independent","aliases":["Deluxe"]},
            "credits":[{"artist_id":artist_a["id"],"credited_name":"Twin A","joinphrase":" & "},
                       {"artist_id":artist_b["id"],"credited_name":"Twin B","joinphrase":""}],
            "tracks":[{"disc":2,"position":1,"recording_id":other["id"]},
                      {"disc":1,"position":1,"recording_id":track["id"]}]
        }
    });
    let mut invalid = command.clone();
    invalid["edition"]["tracks"][1]["disc"] = json!(2);
    assert_eq!(
        commit(&app, &admin, invalid).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM release_groups")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );

    let key = Uuid::new_v4();
    let (status, album) = call(
        &app,
        "POST",
        BASE,
        Some(&admin),
        Some(command.clone()),
        Some(key),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{album}");
    let replay = call(
        &app,
        "POST",
        BASE,
        Some(&admin),
        Some(command.clone()),
        Some(key),
    )
    .await;
    assert_eq!(replay, (status, album.clone()));
    let group_id = album["entity"]["group_id"].as_str().unwrap();
    let (_, group) = call(
        &app,
        "GET",
        &format!("{BASE}/release_group/{group_id}"),
        Some(&admin),
        None,
        None,
    )
    .await;
    assert_eq!(group["entity"]["release_type"], "compilation");
    assert_eq!(group["entity"]["first_date"], "2023");
    assert_eq!(group["entity"]["aliases"], json!(["Collection"]));
    assert_eq!(album["entity"]["release_date"], "2024-02");
    assert_eq!(album["entity"]["details"]["label"], "Independent");
    assert_eq!(album["entity"]["credits"][1]["artist_id"], artist_b["id"]);
    assert_eq!(album["entity"]["tracks"][0]["recording_id"], track["id"]);
    assert_eq!(album["entity"]["tracks"][1]["recording_id"], other["id"]);

    command["current_group"] = json!({"id":group_id,"revision":group["revision"]});
    command["current_edition"] = json!({"id":album["id"],"revision":album["revision"]});
    command["edition"]["title"] = json!("New title");
    command["edition"]["release_date"] = Value::Null;
    command["edition"]["tracks"] = Value::Null;
    let (updated, result) = commit(&app, &admin, command.clone()).await;
    assert_eq!(updated, StatusCode::OK, "{result}");
    assert_eq!(result["id"], album["id"]);
    assert_eq!(result["entity"]["group_id"], group_id);
    assert_eq!(result["entity"]["tracks"], album["entity"]["tracks"]);
    assert!(result["entity"]["release_date"].is_null());
    assert_eq!(commit(&app, &admin, command).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn edition_access_and_group_identity_are_independent() {
    let folder = tempfile::tempdir().unwrap();
    let (db, app, admin) = setup(folder.path()).await;
    sqlx::query(
        "INSERT INTO users SELECT ?, 'Listener', 'listener',password_hash,'user',
        'active',1,created_at,updated_at FROM users WHERE role='admin'",
    )
    .bind(Uuid::new_v4().to_string())
    .execute(&db)
    .await
    .unwrap();
    let listener = login(&app, "Listener").await;
    let artist = create(&app, &admin, artist("Local artist")).await;
    let mut command = json!({
        "operation":"save_album",
        "group":{"kind":"release_group","title":"Same title","release_type":"album"},
        "edition":{"title":"Same title","credits":[{"artist_id":artist["id"],"credited_name":"Local artist","joinphrase":""}]}
    });
    assert_eq!(
        commit(&app, &listener, command.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    let (_, first) = commit(&app, &admin, command.clone()).await;
    let (_, unrelated) = commit(&app, &admin, command.clone()).await;
    let group = first["entity"]["group_id"].as_str().unwrap();
    let other_group = unrelated["entity"]["group_id"].as_str().unwrap();
    assert_ne!(group, other_group);
    let (_, current) = call(
        &app,
        "GET",
        &format!("{BASE}/release_group/{group}"),
        Some(&admin),
        None,
        None,
    )
    .await;
    let (_, other) = call(
        &app,
        "GET",
        &format!("{BASE}/release_group/{other_group}"),
        Some(&admin),
        None,
        None,
    )
    .await;
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{BASE}/release_group/{group}"),
            Some(&listener),
            None,
            None
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    command["group"] = Value::Null;
    command["current_group"] = json!({"id":group,"revision":current["revision"]});
    command["edition"]["title"] = json!("Deluxe");
    let (status, second) = commit(&app, &admin, command.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{second}");
    assert_ne!(first["id"], second["id"]);
    assert_eq!(second["entity"]["group_id"], first["entity"]["group_id"]);

    command["current_edition"] = json!({"id":second["id"],"revision":second["revision"]});
    command["current_group"] = json!({"id":other_group,"revision":other["revision"]});
    assert_eq!(commit(&app, &admin, command).await.0, StatusCode::CONFLICT);
    let (_, viewed) = call(
        &app,
        "GET",
        &format!("/v1/catalog/releases/{}", second["id"].as_str().unwrap()),
        Some(&listener),
        None,
        None,
    )
    .await;
    assert_eq!(viewed["id"], second["id"]);
    assert_eq!(viewed["group_id"], group);
    assert_eq!(viewed["title"], "Deluxe");
}

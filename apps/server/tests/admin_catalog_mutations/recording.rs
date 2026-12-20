use super::*;

#[tokio::test]
async fn stable_recording_with_two_placements_preview_revisions_and_separate_versions() {
    let dir = tempfile::tempdir().unwrap();
    let (db, app, admin) = setup(dir.path()).await;
    let a = create(&app, &admin, artist("Identical Artist")).await;
    let b = create(&app, &admin, artist("Identical Artist")).await;
    let old = create(
        &app,
        &admin,
        json!({
            "kind":"recording","title":"Same song","duration_ms":234567,"version_kind":"original",
            "credits":[{"artist_id":a["id"],"role":"credited"}]
        }),
    )
    .await;
    let remix = create(
        &app,
        &admin,
        json!({
            "kind":"recording","title":"Same song","version_kind":"remix",
            "credits":[{"artist_id":b["id"],"role":"credited"}]
        }),
    )
    .await;
    let group = create(
        &app,
        &admin,
        json!({"kind":"release_group","title":"Collection","release_type":"album"}),
    )
    .await;
    let mut releases = Vec::new();
    for title in ["First edition", "Second edition"] {
        releases.push(create(&app,&admin,json!({
            "kind":"release","title":title,"group_id":group["id"],
            "tracks":[{"disc":1,"position":1,"recording_id":old["id"]},{"disc":1,"position":2,"recording_id":remix["id"]}]
        })).await);
    }
    let rid = old["id"].as_str().unwrap();
    let (owner, device): (String, String) = sqlx::query_as(
        "SELECT d.user_id,d.id FROM devices d JOIN users u ON u.id=d.user_id WHERE u.role='admin' LIMIT 1",
    ).fetch_one(&db).await.unwrap();
    let event = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO likes(user_id,entity_id,active,version,changed_at) VALUES(?,?,1,1,0)")
        .bind(&owner)
        .bind(rid)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO listening_events(device_id,event_id,user_id,attempt_id,recording_id,seq,wall_at,received_at,payload)
        VALUES(?,?,?,?,?,1,0,0,'{}')")
        .bind(device).bind(&event).bind(&owner).bind(Uuid::new_v4().to_string()).bind(rid).execute(&db).await.unwrap();
    let url = format!("{BASE}/recording/{rid}");
    let (_, view) = call(&app, "GET", &url, Some(&admin), None, None).await;
    let mut edit = json!({
        "recording":{"title":"Manual title","version_kind":"live","aliases":["Alternate Title"],
            "credits":[{"artist_id":b["id"],"role":"credited"},{"artist_id":a["id"],"role":"featured"}]},
        "current_recording":{"id":rid,"revision":view["revision"]},
        "placements":[
            {"release_id":releases[0]["id"],"revision":releases[0]["revision"],"positions":[{"disc":2,"position":3}]},
            {"release_id":releases[1]["id"],"revision":releases[1]["revision"],"positions":[]}
        ]
    });
    let (status, preview) = call(
        &app,
        "POST",
        &format!("{BASE}/recording-preview"),
        Some(&admin),
        Some(edit.clone()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(preview["changes"].as_array().unwrap().len(), 2);
    assert_eq!(
        call(&app, "GET", &url, Some(&admin), None, None).await.1,
        view
    );
    let mut bad = edit.clone();
    bad["placements"][0]["positions"] = json!([{"disc":1,"position":2}]);
    bad["operation"] = json!("save_recording");
    assert_eq!(commit(&app, &admin, bad).await.0, StatusCode::CONFLICT);
    assert_eq!(
        call(&app, "GET", &url, Some(&admin), None, None).await.1,
        view
    );

    edit["operation"] = json!("save_recording");
    let (status, updated) = commit(&app, &admin, edit.clone()).await;
    assert_eq!(status, StatusCode::OK, "{updated}");
    assert_eq!(updated["id"], rid);
    assert_eq!(updated["entity"]["duration_ms"], 234567);
    assert_eq!(updated["entity"]["credits"][0]["artist_id"], b["id"]);
    assert_eq!(updated["entity"]["aliases"], json!(["Alternate Title"]));
    assert_eq!(updated["placements"].as_array().unwrap().len(), 1);
    assert_eq!(updated["placements"][0]["positions"][0]["disc"], 2);
    let untouched: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM release_tracks WHERE recording_id=? AND position=2",
    )
    .bind(remix["id"].as_str().unwrap())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(untouched, 2);
    let liked: bool =
        sqlx::query_scalar("SELECT active FROM likes WHERE user_id=? AND entity_id=?")
            .bind(&owner)
            .bind(rid)
            .fetch_one(&db)
            .await
            .unwrap();
    assert!(liked);
    let heard: String =
        sqlx::query_scalar("SELECT recording_id FROM listening_events WHERE event_id=?")
            .bind(&event)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(heard, rid);
    let (_, search) = call(
        &app,
        "GET",
        "/v1/catalog/search?q=Alternate+Title&kind=recording",
        Some(&admin),
        None,
        None,
    )
    .await;
    assert_eq!(search["items"][0]["recording"]["id"], rid);

    assert_eq!(commit(&app, &admin, edit).await.0, StatusCode::CONFLICT);
    let bad_duration = json!({
        "operation":"save_recording","current_recording":{"id":rid,"revision":updated["revision"]},
        "recording":{"title":"Changed duration","version_kind":"live","aliases":[],"duration_ms":42000},
        "placements":[]
    });
    assert_eq!(
        commit(&app, &admin, bad_duration).await.0,
        StatusCode::CONFLICT
    );
    let new_duration = json!({"operation":"save_recording","recording":{
        "title":"Duration at creation","version_kind":"original","aliases":[],"duration_ms":204000,
        "credits":[{"artist_id":a["id"],"role":"credited"}]},"placements":[]});
    let (status, created) = commit(&app, &admin, new_duration).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["entity"]["duration_ms"], 204000);
    let path = format!("/v1/catalog/recordings/{}", created["id"].as_str().unwrap());
    let (status, resolved) = call(&app, "GET", &path, Some(&admin), None, None).await;
    assert_eq!(status, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["duration_ms"], 204000);
}

#[tokio::test]
async fn preview_never_writes_and_imported_positions_cannot_be_removed() {
    let dir = tempfile::tempdir().unwrap();
    let (db, app, admin) = setup(dir.path()).await;
    sqlx::query("INSERT INTO users SELECT ?, 'Listener', 'listener',password_hash,'user','active',1,created_at,updated_at FROM users WHERE role='admin'")
        .bind(Uuid::new_v4().to_string()).execute(&db).await.unwrap();
    let listener = login(&app, "Listener").await;
    let a = create(&app, &admin, artist("Artist")).await;
    let created = json!({
        "recording":{"title":"New song","version_kind":"original","aliases":[],"credits":[{"artist_id":a["id"],"role":"credited"}]},
        "placements":[]
    });
    let endpoint = format!("{BASE}/recording-preview");
    let (status, _) = call(
        &app,
        "POST",
        &endpoint,
        Some(&listener),
        Some(created.clone()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let mut command = created.clone();
    command["operation"] = json!("save_recording");
    assert_eq!(
        commit(&app, &listener, command.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    let (status, preview) = call(
        &app,
        "POST",
        &endpoint,
        Some(&admin),
        Some(created.clone()),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{preview}");
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM recordings")
            .fetch_one(&db)
            .await
            .unwrap(),
        0
    );
    let (status, track) = commit(&app, &admin, command.clone()).await;
    assert_eq!(status, StatusCode::CREATED, "{track}");
    let duration_locked: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM recording_metadata_locks WHERE recording_id=? AND field='duration_ms')")
        .bind(track["id"].as_str().unwrap()).fetch_one(&db).await.unwrap();
    assert!(!duration_locked);
    let group = create(
        &app,
        &admin,
        json!({"kind":"release_group","title":"From archive","release_type":"album"}),
    )
    .await;
    let rel = create(
        &app,
        &admin,
        json!({
            "kind":"release","title":"From archive","group_id":group["id"],
            "tracks":[{"disc":1,"position":1,"recording_id":track["id"]}]
        }),
    )
    .await;
    let release_id = rel["id"].as_str().unwrap();
    let rid = track["id"].as_str().unwrap();
    sqlx::query("INSERT INTO release_track_metadata VALUES(?,1,1,?,'Original title','01')")
        .bind(release_id)
        .bind(Uuid::new_v4().to_string())
        .execute(&db)
        .await
        .unwrap();
    let (_, current) = call(
        &app,
        "GET",
        &format!("{BASE}/recording/{rid}"),
        Some(&admin),
        None,
        None,
    )
    .await;
    assert_eq!(current["placements"][0]["positions"][0]["locked"], true);
    command["current_recording"] = json!({"id":rid,"revision":current["revision"]});
    command["placements"] =
        json!([{"release_id":release_id,"revision":rel["revision"],"positions":[]}]);
    let mut review = command.clone();
    review.as_object_mut().unwrap().remove("operation");
    assert_eq!(
        call(&app, "POST", &endpoint, Some(&admin), Some(review), None)
            .await
            .0,
        StatusCode::CONFLICT
    );
    assert_eq!(commit(&app, &admin, command).await.0, StatusCode::CONFLICT);
    assert_eq!(
        sqlx::query_scalar::<_, i64>(
            "SELECT COUNT(*) FROM release_track_metadata WHERE release_id=?"
        )
        .bind(release_id)
        .fetch_one(&db)
        .await
        .unwrap(),
        1
    );
}

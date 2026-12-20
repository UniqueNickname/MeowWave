use super::*;

#[tokio::test]
async fn admin_upload_requires_live_storage_and_reset_preserves_the_verified_bytes() {
    artwork_upload_cycle("artist").await;
}

#[tokio::test]
async fn recording_artwork_can_be_uploaded_and_replaced() {
    artwork_upload_cycle("recording").await;
}

async fn artwork_upload_cycle(kind: &str) {
    let directory = tempfile::tempdir().unwrap();
    let (db, app) = setup(directory.path()).await;
    let owner = owner_token(&app).await;
    create_user(&app, &owner, "Artwork listener").await;
    let login = login(&app, "Artwork listener", "a replacement synthetic password").await;
    let listener = login["access_token"].as_str().unwrap();
    let entity = Uuid::new_v4();
    let sql = if kind == "recording" {
        "INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision) VALUES (?,'Song','song','original',1,1)"
    } else {
        "INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,'Artist','artist',1)"
    };
    sqlx::query(sql)
        .bind(entity.to_string())
        .execute(&db)
        .await
        .unwrap();

    let path = format!("/v1/admin/artwork/{kind}/{entity}");
    assert_eq!(
        call_key(&app, Method::GET, &path, Some(listener), None, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    let target = json!({"kind":kind,"id":entity});
    let digest = "1".repeat(64);
    let issue = "/v1/admin/artwork/upload-ticket";
    let upload = json!({"target":target,"revision":0,"digest":digest,"size_bytes":120});
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            issue,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&upload)
        )
        .await
        .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            issue,
            Some(listener),
            Some(Uuid::new_v4()),
            Some(&upload)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );

    let node = Uuid::new_v4();
    let (_, pairing) = call_key(
        &app,
        Method::POST,
        "/v1/admin/storage/pairings",
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&json!({"node_id": node, "endpoint":"https://storage.example"})),
    )
    .await;
    let (status, paired) = call_key(
        &app,
        Method::POST,
        "/v1/storage/pair",
        None,
        None,
        Some(&json!({"node_id":node,"token":pairing["token"]})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{paired}");
    let storage = paired["credential"].as_str().unwrap();
    let (status, heartbeat) = call_key(
        &app,
        Method::POST,
        "/v1/storage/heartbeat",
        Some(storage),
        None,
        Some(&json!({"generation":1,"disk_total_bytes":10000000,"disk_free_bytes":9000000})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{heartbeat}");
    let (status, grant) = call_key(
        &app,
        Method::POST,
        issue,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&upload),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{grant}");
    let claim = json!({"ticket": grant["ticket"], "generation":1});
    let preflight = "/v1/storage/artwork-override/authorize";
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            preflight,
            Some(listener),
            None,
            Some(&claim)
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            preflight,
            Some(storage),
            None,
            Some(&claim)
        )
        .await
        .0,
        StatusCode::OK
    );
    let complete = "/v1/storage/artwork-override/complete";
    let proof = json!({"claim":claim,"mime_type":"image/png","width":32,"height":32});
    let (status, first) = call_key(
        &app,
        Method::POST,
        complete,
        Some(storage),
        None,
        Some(&proof),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{first}");
    assert_eq!(first, json!({"revision":1}));
    assert_eq!(
        call_key(
            &app,
            Method::POST,
            complete,
            Some(storage),
            None,
            Some(&proof)
        )
        .await,
        (StatusCode::OK, first)
    );
    let read = "/v1/storage/artwork-override-ticket";
    let (status, chosen) = call_key(
        &app,
        Method::POST,
        read,
        Some(listener),
        None,
        Some(&target),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{chosen}");
    assert_eq!(chosen["selected"], "upload");
    assert_eq!(chosen["grant"]["object_key"], digest);
    let revision = if kind == "recording" {
        let second_digest = "2".repeat(64);
        let replacement =
            json!({"target":target,"revision":1,"digest":second_digest,"size_bytes":120});
        let (status, grant) = call_key(
            &app,
            Method::POST,
            issue,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&replacement),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{grant}");
        let proof = json!({"claim":{"ticket":grant["ticket"],"generation":1},"mime_type":"image/png","width":32,"height":32});
        let (status, result) = call_key(
            &app,
            Method::POST,
            complete,
            Some(storage),
            None,
            Some(&proof),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{result}");
        let (status, current) = call_key(
            &app,
            Method::POST,
            read,
            Some(listener),
            None,
            Some(&target),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{current}");
        assert_eq!(current["grant"]["object_key"], second_digest);
        let owner: String =
            sqlx::query_scalar("SELECT recording_id FROM artwork_assets WHERE sha256=?")
                .bind(&second_digest)
                .fetch_one(&db)
                .await
                .unwrap();
        assert_eq!(owner, entity.to_string());
        2
    } else {
        1
    };
    let lock = json!({"revision":revision,"edit":{"operation":"set_lock","locked":true}});
    let (status, locked) = call_key(
        &app,
        Method::PUT,
        &path,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&lock),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{locked}");
    assert_eq!(locked["locked"], true);
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            &path,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&lock)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let reset = json!({"revision":revision+1,"edit":{"operation":"reset"}});
    let (status, cleared) = call_key(
        &app,
        Method::PUT,
        &path,
        Some(&owner),
        Some(Uuid::new_v4()),
        Some(&reset),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    assert_eq!(cleared["selected"], Value::Null);
    assert_eq!(cleared["locked"], false);
    let saved: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM storage_objects WHERE object_key=? AND status='ready'",
    )
    .bind(&digest)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(saved, 1);
}

#[tokio::test]
async fn deezer_preview_exposes_only_the_exact_artists_artwork_to_admins() {
    let directory = tempfile::tempdir().unwrap();
    let (db, app) = setup(directory.path()).await;
    let owner = owner_token(&app).await;
    create_user(&app, &owner, "Preview listener").await;
    let login = login(&app, "Preview listener", "a replacement synthetic password").await;
    let listener = login["access_token"].as_str().unwrap();
    let artist = Uuid::new_v4();
    let other = Uuid::new_v4();
    let exact_url = "https://cdn-images.dzcdn.net/images/artist/exact/500x500-000000-80-0-0.jpg";
    for (id, external, artwork) in [
        (artist, "123", exact_url),
        (
            other,
            "456",
            "https://example.invalid/images/artist/other.jpg",
        ),
    ] {
        sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,'Same name','same name',1)")
            .bind(id.to_string()).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO discovery_artist_identities (discovery_id,artist_id,artwork) VALUES (?,?,?)")
            .bind(external).bind(id.to_string()).bind(artwork).execute(&db).await.unwrap();
    }
    let path = format!("/v1/admin/artwork/artist/{artist}");
    let (status, data) = call_key(&app, Method::GET, &path, Some(&owner), None, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(data["options"][0]["choice"], "deezer_artist");
    assert_eq!(data["options"][0]["preview_url"], exact_url);
    let (_, data) = call_key(
        &app,
        Method::GET,
        &format!("/v1/admin/artwork/artist/{other}"),
        Some(&owner),
        None,
        None,
    )
    .await;
    assert_eq!(data["options"], json!([]));
    for path in [path.clone(), format!("{path}/preview/deezer_artist")] {
        let (status, _) = call_key(&app, Method::GET, &path, Some(listener), None, None).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }
}

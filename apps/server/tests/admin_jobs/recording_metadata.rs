use super::*;

#[tokio::test]
async fn recording_metadata_requires_admin_and_revision_and_keeps_canonical_references() {
    let root = tempfile::tempdir().unwrap();
    let (db, app) = setup(root.path()).await;
    let owner = owner_token(&app).await;
    let listener_id = create_user(&app, &owner, "Слушатель").await;
    let listener = login(&app, "Слушатель", "a replacement synthetic password").await;
    let listener = listener["access_token"].as_str().unwrap();
    let id = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO recordings(id,title,sort_key,duration_ms,version_kind,added_at,revision) VALUES(?,'Original','original',150000,'master',0,1)")
        .bind(&id).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO catalog_external_ids(provider,entity_kind,external_id,recording_id,verified) VALUES('musicbrainz','recording',?,?,1)")
        .bind(Uuid::new_v4().to_string()).bind(&id).execute(&db).await.unwrap();
    sqlx::query("INSERT INTO likes(user_id,entity_id,version,active,changed_at) VALUES(?,?,1,1,0)")
        .bind(&listener_id)
        .bind(&id)
        .execute(&db)
        .await
        .unwrap();

    let playlist = Uuid::new_v4().to_string();
    let position = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO playlists(id,user_id,title,revision) VALUES(?,?,'Fixture',1)")
        .bind(&playlist)
        .bind(&listener_id)
        .execute(&db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO playlist_items(id,user_id,playlist_id,recording_id,order_key) VALUES(?,?,?,?,1)")
        .bind(&position).bind(&listener_id).bind(&playlist).bind(&id).execute(&db).await.unwrap();

    let path = format!("/v1/admin/recordings/{id}/metadata");
    let set = json!({"revision":1, "edit":{"operation":"set_title","value":"Бэкко ベッコ"}});
    assert_eq!(
        call_key(&app, Method::GET, &path, None, None, None).await.0,
        StatusCode::UNAUTHORIZED
    );
    assert_eq!(
        call_key(&app, Method::GET, &path, Some(listener), None, None)
            .await
            .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            &path,
            Some(listener),
            Some(Uuid::new_v4()),
            Some(&set)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        call_key(&app, Method::PUT, &path, Some(&owner), None, Some(&set))
            .await
            .0,
        StatusCode::BAD_REQUEST
    );
    let key = Uuid::new_v4();
    let (status, state) = call_key(
        &app,
        Method::PUT,
        &path,
        Some(&owner),
        Some(key),
        Some(&set),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(
        state,
        json!({"revision":2, "locks":[{"revision":2,"field":"title"}]})
    );
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            &path,
            Some(&owner),
            Some(key),
            Some(&set)
        )
        .await,
        (StatusCode::OK, state)
    );
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            &path,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&set)
        )
        .await
        .0,
        StatusCode::CONFLICT
    );

    let replacement = json!({"revision":2, "edit":{"operation":"set_duration_ms","value":-1}});
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            &path,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&replacement)
        )
        .await
        .0,
        StatusCode::BAD_REQUEST
    );
    let unlock = json!({"revision":2, "edit":{"operation":"unlock","field":"title"}});
    assert_eq!(
        call_key(
            &app,
            Method::PUT,
            &path,
            Some(&owner),
            Some(Uuid::new_v4()),
            Some(&unlock)
        )
        .await,
        (StatusCode::OK, json!({"revision":3, "locks":[]}))
    );
    let (title, revision): (String, i64) =
        sqlx::query_as("SELECT title,revision FROM recordings WHERE id=?")
            .bind(&id)
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!((title, revision), ("Бэкко ベッコ".into(), 3));
    let counts: (i64, i64, i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM recordings),
                (SELECT count(*) FROM likes WHERE user_id=?1 AND entity_id=?2 AND active=1),
                (SELECT count(*) FROM catalog_external_ids WHERE recording_id=?2 AND verified=1),
                (SELECT count(*) FROM audit_log WHERE action='update_recording_metadata' AND target_id=?2),
                (SELECT count(*) FROM change_log WHERE kind='recording' AND entity_key=?2)",
    ).bind(&listener_id).bind(&id).fetch_one(&db).await.unwrap();
    assert_eq!(counts, (1, 1, 1, 2, 2));
    let kept: (String, String, i64) = sqlx::query_as(
        "SELECT playlist_id,recording_id,order_key FROM playlist_items WHERE id=? AND deleted_at IS NULL",
    ).bind(&position).fetch_one(&db).await.unwrap();
    assert_eq!(kept, (playlist, id.clone(), 1));
    let (value, confidence, observed_at): (String, f64, i64) = sqlx::query_as(
        "SELECT value,confidence,observed_at FROM metadata_evidence
         WHERE kind='recording' AND entity_id=? AND field='title' AND origin='manual_override'",
    )
    .bind(&id)
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_str::<Value>(&value).unwrap(),
        "Бэкко ベッコ"
    );
    assert_eq!(confidence, 1.0);
    assert!(observed_at > 0);
}

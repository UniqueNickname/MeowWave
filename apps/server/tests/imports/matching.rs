use super::*;

#[tokio::test]
async fn import_does_not_suggest_same_title_by_unrelated_artist() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();
    let (status, created) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &json!({
            "source": "json",
            "items": [
                {"line_id":"wrong-artist","title":"Aurora","artists":["Unrelated artist"]},
                {"line_id":"no-artist","title":"Aurora"}
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let items = &created["preview"]["items"];
    assert_eq!(items[0]["state"], "unmatched");
    assert!(items[0]["candidates"].is_null());
    assert_eq!(items[1]["state"], "probable");
    database.close().await;
}

#[tokio::test]
async fn artist_filter_precedes_candidate_limit() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let other_artist = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO artists (id,name,sort_key,country,created_at) VALUES (?, 'Other', 'other', 'JP', 1)")
        .bind(&other_artist)
        .execute(&database)
        .await
        .unwrap();
    for _ in 0..30 {
        let id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,explicit,added_at,revision,merged_to) VALUES (?, 'Aurora', 'aurora', 200000, 'original', 0, 100, 1, NULL)")
            .bind(&id)
            .execute(&database)
            .await
            .unwrap();
        sqlx::query("INSERT INTO recording_credits (recording_id,position,artist_id,role) VALUES (?,0,?,'primary')")
            .bind(&id)
            .bind(&other_artist)
            .execute(&database)
            .await
            .unwrap();
    }
    let (_, session) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let token = session["access_token"].as_str().unwrap();
    let (status, created) = post_json(
        &router,
        "/v1/me/imports/preview",
        token,
        None,
        &json!({
            "source": "json",
            "items": [{"line_id":"right-artist","title":"Aurora","artists":["Aria"]}]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(created["preview"]["items"][0]["state"], "exact");
    assert_eq!(
        created["preview"]["items"][0]["recording"]["id"],
        RECORDING_AURORA
    );
    database.close().await;
}

use super::*;

#[tokio::test]
async fn artist_and_liked_contexts_are_ranked_without_attributing_plain_tracks() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (_, owner) = login(&router, "Владелец", PASSWORD, device).await;
    let token = owner["access_token"].as_str().unwrap();
    let user: String = sqlx::query_scalar("SELECT id FROM users WHERE username = 'Владелец'")
        .fetch_one(&database)
        .await
        .unwrap();
    let artist = Uuid::new_v4().to_string();
    let recording = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?, 'Artist', 'artist', 0)")
        .bind(&artist)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
         VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(&recording)
    .execute(&database)
    .await
    .unwrap();
    for (context, offset) in [
        (json!({"kind":"artist","id":artist}), 1000_i64),
        (json!({"kind":"liked","id":user}), 2000),
        (json!({"kind":"liked","id":Uuid::new_v4()}), 3000),
        (json!({"kind":"track"}), 4000),
    ] {
        sqlx::query(
            "INSERT INTO playback_attempts
             (device_id,attempt_id,user_id,recording_id,first_seq,started_at,listened_ms,
              unique_ms,union_ranges,context)
             VALUES (?,?,?,?,1,CAST(unixepoch('subsec') * 1000 AS INTEGER) - ?,60000,0,'[]',?)",
        )
        .bind(device.to_string())
        .bind(Uuid::new_v4().to_string())
        .bind(&user)
        .bind(&recording)
        .bind(offset)
        .bind(context.to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    for view in ["collections", "frequent"] {
        let path = format!("/v1/me/listening/recent?view={view}");
        let (status, page) = protected(&router, Method::GET, &path, Some(token)).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        let items = page["items"].as_array().unwrap();
        assert_eq!(items.len(), 2);
        let artist_item = items.iter().find(|item| item["kind"] == "artist").unwrap();
        let liked_item = items.iter().find(|item| item["kind"] == "liked").unwrap();
        assert_eq!(artist_item["artist"]["id"], artist);
        assert_eq!(artist_item["artist"]["name"], "Artist");
        assert_eq!(liked_item["id"], user);
        assert_eq!(liked_item["listened_ms"], 60000);
    }
}

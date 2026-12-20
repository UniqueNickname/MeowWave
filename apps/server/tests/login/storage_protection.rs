use axum::http::{Method, StatusCode};
use serde_json::{json, Value};
use uuid::Uuid;

use super::support::{login, propose, protected, setup, PASSWORD};

async fn evidence(router: &axum::Router, token: &str, id: &str) -> Value {
    let path = format!("/v1/me/storage/protection?recording_ids={id}");
    let (status, body) = protected(router, Method::GET, &path, Some(token)).await;
    assert_eq!(status, StatusCode::OK);
    body
}

#[tokio::test]
async fn respects_all_protection_reasons_and_invalidates_stale_evidence() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let token = owner["access_token"].as_str().unwrap();
    let user: String = sqlx::query_scalar("SELECT id FROM users")
        .fetch_one(&database)
        .await
        .unwrap();
    let (_, track) = propose(
        &router,
        Some(token),
        Uuid::new_v4(),
        &json!({"title":"Track","artists":["Artist"],"version_kind":"original","provenance":"manual"}),
    )
    .await;
    let id = track["id"].as_str().unwrap();
    let first = evidence(&router, token, id).await;
    assert_eq!(first["items"][0]["protected"], false);
    let unknown = evidence(&router, token, &Uuid::new_v4().to_string()).await;
    assert_eq!(unknown["items"][0]["protected"], true);

    sqlx::query("INSERT INTO likes VALUES (?, ?, 1, 1, 1)")
        .bind(&user)
        .bind(id)
        .execute(&database)
        .await
        .unwrap();
    let liked = evidence(&router, token, id).await;
    assert_eq!(liked["items"][0]["protected"], true);
    assert_ne!(liked["revision"], first["revision"]);
    sqlx::query("UPDATE likes SET active = 0, version = 2 WHERE user_id = ?")
        .bind(&user)
        .execute(&database)
        .await
        .unwrap();
    let unliked = evidence(&router, token, id).await;
    assert_eq!(unliked["items"][0]["protected"], false);
    assert_ne!(unliked["revision"], liked["revision"]);

    let playlist = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO playlists (id, user_id, title, revision) VALUES (?, ?, 'Saved', 1)")
        .bind(&playlist)
        .bind(&user)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO playlist_items VALUES (?, ?, ?, ?, 1, NULL)")
        .bind(Uuid::new_v4().to_string())
        .bind(&user)
        .bind(&playlist)
        .bind(id)
        .execute(&database)
        .await
        .unwrap();
    let in_playlist = evidence(&router, token, id).await;
    assert_eq!(in_playlist["items"][0]["protected"], true);
    sqlx::query("UPDATE playlists SET deleted_at = 1 WHERE id = ?")
        .bind(&playlist)
        .execute(&database)
        .await
        .unwrap();
    assert_eq!(
        evidence(&router, token, id).await["items"][0]["protected"],
        false
    );

    let group = Uuid::new_v4().to_string();
    let release = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO release_groups(id,title,sort_key,type,first_date,date_precision,created_at) VALUES (?, 'Album', 'album', 'album', NULL, 'unknown', 1)",
    )
    .bind(&group)
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO releases(id,group_id,title,release_date,date_precision,territory,cover_ref,revision) VALUES (?, ?, 'Album', NULL, 'unknown', NULL, NULL, 1)")
        .bind(&release)
        .bind(&group)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO release_tracks VALUES (?, 1, 1, ?)")
        .bind(&release)
        .bind(id)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO saved_albums VALUES (?, ?, 1, 1, 1)")
        .bind(&user)
        .bind(&group)
        .execute(&database)
        .await
        .unwrap();
    let album = evidence(&router, token, id).await;
    assert_eq!(album["items"][0]["protected"], true);
    sqlx::query("UPDATE saved_albums SET active = 0, version = 2 WHERE user_id = ?")
        .bind(&user)
        .execute(&database)
        .await
        .unwrap();
    let removed = evidence(&router, token, id).await;
    assert_eq!(removed["items"][0]["protected"], false);
    assert_ne!(removed["revision"], album["revision"]);
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("/v1/me/storage/protection?recording_ids={id}"),
            None,
        )
        .await
        .0,
        StatusCode::UNAUTHORIZED
    );
}

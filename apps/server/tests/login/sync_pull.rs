use axum::http::Method;
use axum::http::StatusCode;
use meowwave_server::auth::auth_router;
use meowwave_server::open_database;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, playlist_post, propose, protected, setup, PASSWORD};

#[tokio::test]
async fn sync_pull_pages_visible_changes_and_rejects_foreign_or_expired_cursors() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let path = "/v1/sync/pull";
    let (status, error) = protected(&router, Method::GET, path, None).await;
    assert_eq!(
        (status, error["code"].as_str()),
        (StatusCode::UNAUTHORIZED, Some("AUTH_SESSION_EXPIRED"))
    );
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, owner) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let owner = owner["access_token"].as_str();
    let bob = bob["access_token"].as_str();
    let recording = json!({"title":"Common track","artists":["Artist"],"version_kind":"original","provenance":"manual"});
    let key = Uuid::new_v4();
    let published = propose(&router, owner, key, &recording).await;
    assert_eq!(published.0, StatusCode::CREATED);
    assert_eq!(propose(&router, owner, key, &recording).await, published);
    let private = json!({"id":Uuid::new_v4(),"title":"Private playlist"});
    assert_eq!(
        playlist_post(&router, owner.unwrap(), Uuid::new_v4(), &private)
            .await
            .0,
        StatusCode::CREATED
    );
    let shared = json!({"id":Uuid::new_v4(),"title":"Bob's playlist"});
    assert_eq!(
        playlist_post(&router, bob.unwrap(), Uuid::new_v4(), &shared)
            .await
            .0,
        StatusCode::CREATED
    );

    let (status, page) = protected(&router, Method::GET, &format!("{path}?limit=1"), owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(page["has_more"], true);
    assert_eq!(
        page["items"],
        json!([{
            "seq":1,"scope":"catalog","kind":"recording","entity_id":published.1["id"],
            "version":1,"action":"upsert","payload":published.1
        }])
    );
    let next = format!("{path}?cursor={}", page["next_cursor"].as_str().unwrap());
    let (_, tail) = protected(&router, Method::GET, &next, owner).await;
    assert_eq!(tail["has_more"], false);
    assert_eq!(
        tail["items"],
        json!([{
            "seq":2,"scope":"personal","kind":"playlist","entity_id":private["id"],
            "version":1,"action":"upsert",
            "payload":{"id":private["id"],"title":private["title"],"revision":1,"item_count":0}
        }])
    );
    let (_, replay) = protected(&router, Method::GET, &next, owner).await;
    assert_eq!(replay["items"], tail["items"]);
    for query in [
        &next,
        &format!("{path}?cursor=invalid"),
        &format!("{path}?limit=251"),
    ] {
        assert_eq!(
            protected(&router, Method::GET, query, bob).await.0,
            StatusCode::BAD_REQUEST
        );
    }
    let (_, bob_page) = protected(&router, Method::GET, path, bob).await;
    assert_eq!(bob_page["items"].as_array().unwrap().len(), 2);
    assert_eq!(bob_page["items"][1]["entity_id"], shared["id"]);

    drop(router);
    database.close().await;
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let router = auth_router(database.clone(), &directory.path().join("test-signing-key"))
        .await
        .unwrap();

    // Removing the retained prefix must leave a cursor at its watermark usable.
    sqlx::query("UPDATE sync_state SET retained_through = 3")
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("DELETE FROM change_log WHERE seq <= 3")
        .execute(&database)
        .await
        .unwrap();
    let current = format!("{path}?cursor={}", tail["next_cursor"].as_str().unwrap());
    let (status, empty) = protected(&router, Method::GET, &current, owner).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(empty["items"], json!([]));
    assert_eq!(empty["has_more"], false);
    let (status, expired) = protected(&router, Method::GET, &next, owner).await;
    assert_eq!(
        (status, expired["code"].as_str()),
        (StatusCode::GONE, Some("CURSOR_EXPIRED"))
    );

    sqlx::query("INSERT INTO change_log (audience_id, scope, kind, entity_key, version, operation, created_at)
                 SELECT user_id, 'personal', 'playlist', id, 2, 'delete', 0 FROM playlists WHERE id = ?")
        .bind(private["id"].as_str().unwrap()).execute(&database).await.unwrap();
    let (_, deletion) = protected(&router, Method::GET, &current, owner).await;
    assert_eq!(
        deletion["items"],
        json!([{
            "seq":4,"scope":"personal","kind":"playlist","entity_id":private["id"],
            "version":2,"action":"delete"
        }])
    );

    sqlx::query("UPDATE sync_state SET epoch = lower(hex(randomblob(16)))")
        .execute(&database)
        .await
        .unwrap();
    let (status, expired) = protected(&router, Method::GET, &current, owner).await;
    assert_eq!(
        (status, expired["code"].as_str()),
        (StatusCode::GONE, Some("CURSOR_EXPIRED"))
    );
}

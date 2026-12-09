use axum::http::Method;
use axum::http::StatusCode;
use serde_json::json;
use uuid::Uuid;

use super::support::{login, playlist_post, protected, setup, snapshot_post, sync_push, PASSWORD};

#[tokio::test]
async fn sync_deletes_playlist_once_and_publishes_private_tombstone() {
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
    let (_, peer) = login(
        &router,
        "127.0.0.1:1234",
        "Владелец",
        PASSWORD,
        Uuid::new_v4(),
    )
    .await;
    let owner = owner["access_token"].as_str().unwrap();
    let peer = peer["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let [id, item, recording] = std::array::from_fn(|_| Uuid::new_v4());
    let input = json!({"id":id,"title":"Mix"});
    assert_eq!(
        playlist_post(&router, owner, Uuid::new_v4(), &input)
            .await
            .0,
        StatusCode::CREATED
    );
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();

    let op = |seq, kind, version, payload| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":kind,
               "entity_id":id,"base_version":version,"payload":payload})
    };
    let insert = json!({"operations":[op(1,"playlist_item",1,json!({"action":"insert","item_id":item,"recording_id":recording}))]});
    let (_, inserted) = sync_push(&router, owner, &insert).await;
    assert_eq!(inserted["receipts"][0]["version"], 2);
    let feed = "/v1/sync/pull";
    let (_, before) = protected(&router, Method::GET, feed, Some(peer)).await;
    let after = format!("{feed}?cursor={}", before["next_cursor"].as_str().unwrap());
    let delete = json!({"operations":[op(4,"playlist_delete",2,json!({}))]});
    let (_, foreign) = sync_push(&router, bob, &delete).await;
    assert_eq!(foreign["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert!(foreign["receipts"][0].get("version").is_none());
    assert!(foreign["receipts"][0].get("current").is_none());
    let invalid = json!({"operations":[op(2,"playlist_delete",2,json!({"title":"Unexpected"})),
        op(3,"playlist_delete",1,json!({}))]});
    let (_, results) = sync_push(&router, owner, &invalid).await;
    assert_eq!(results["receipts"][0]["code"], "VALIDATION_FAILED");
    assert_eq!(results["receipts"][1]["status"], "conflict");
    assert_eq!(
        results["receipts"][1]["current"],
        inserted["receipts"][0]["current"]
    );

    sqlx::query(
        "CREATE TRIGGER reject_delete_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, owner, &delete).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let playlist = format!("/v1/me/playlists/{id}");
    assert_eq!(
        protected(&router, Method::GET, &playlist, Some(peer))
            .await
            .0,
        StatusCode::OK
    );
    assert_eq!(
        protected(&router, Method::GET, &after, Some(peer)).await.1["items"],
        json!([])
    );
    sqlx::query("DROP TRIGGER reject_delete_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (_, applied) = sync_push(&router, owner, &delete).await;
    assert_eq!(applied["receipts"][0]["status"], "applied");
    assert_eq!(applied["receipts"][0]["version"], 3);
    assert!(applied["receipts"][0].get("current").is_none());
    let (_, retry) = sync_push(&router, owner, &delete).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][0]["version"], 3);
    let mut changed = delete.clone();
    changed["operations"][0]["base_version"] = json!(1);
    assert_eq!(
        sync_push(&router, owner, &changed).await.1["receipts"][0]["code"],
        "IDEMPOTENCY_MISMATCH"
    );
    let subsequent = json!({"operations":[op(1,"playlist_edit",2,json!({"title":"Rename"})),
        op(2,"playlist_item",2,json!({"action":"remove","item_id":item})),
        op(3,"playlist_create",0,json!({"title":"Mix"})),
        op(4,"playlist_delete",2,json!({}))]});
    let (_, results) = sync_push(&router, peer, &subsequent).await;
    assert_eq!(results["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert_eq!(results["receipts"][1]["code"], "PLAYLIST_NOT_FOUND");
    assert_eq!(results["receipts"][2]["status"], "conflict");
    assert!(results["receipts"][2].get("current").is_none());
    assert_eq!(results["receipts"][3]["status"], "duplicate");
    assert_eq!(results["receipts"][3]["version"], 3);
    assert_eq!(
        protected(&router, Method::GET, &playlist, Some(peer))
            .await
            .0,
        StatusCode::NOT_FOUND
    );

    let (_, changes) = protected(&router, Method::GET, &after, Some(peer)).await;
    let rows = changes["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["scope"], "personal");
    assert_eq!(rows[0]["kind"], "playlist");
    assert_eq!(rows[0]["entity_id"], json!(id));
    assert_eq!(rows[0]["version"], 3);
    assert_eq!(rows[0]["action"], "delete");
    assert!(rows[0].get("payload").is_none());
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
    let (_, snapshot) = snapshot_post(&router, peer, Uuid::new_v4()).await;
    let page = format!("/v1/sync/snapshots/{}", snapshot["id"].as_str().unwrap());
    let (_, snapshot) = protected(&router, Method::GET, &page, Some(peer)).await;
    let rows = snapshot["items"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0]["entity_id"], json!(recording));
    let saved: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM playlist_items WHERE id = ?)")
            .bind(item.to_string())
            .fetch_one(&database)
            .await
            .unwrap();
    assert!(saved);
}

#[tokio::test]
async fn sync_edits_playlist_metadata_with_revision_checks_and_retry() {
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
    let owner = owner["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let id = Uuid::new_v4();
    let input = json!({"id":id,"title":"Mix","description":"Original"});
    let (status, before) = playlist_post(&router, owner, Uuid::new_v4(), &input).await;
    assert_eq!(status, StatusCode::CREATED);
    let list = format!("/v1/me/playlists/{id}");
    let edit = |seq, revision, payload| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":"playlist_edit",
        "entity_id":id,"base_version":revision,"payload":payload})
    };
    let rename = json!({"operations":[edit(1,1,json!({"title":"After"}))]});
    sqlx::query(
        "CREATE TRIGGER reject_edit_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'fixture write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, owner, &rename).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(
        protected(&router, Method::GET, &list, Some(owner)).await.1,
        before
    );
    sqlx::query("DROP TRIGGER reject_edit_receipt")
        .execute(&database)
        .await
        .unwrap();
    let (_, applied) = sync_push(&router, owner, &rename).await;
    let receipt = &applied["receipts"][0];
    assert_eq!(receipt["status"], "applied");
    assert_eq!(receipt["version"], 2);
    assert_eq!(
        receipt["current"],
        json!({"id":id,"title":"After","description":"Original","revision":2,"item_count":0})
    );

    let batch = json!({"operations":[edit(2,1,json!({"title":"After"})),edit(3,2,json!({"title":"After"})),
        edit(4,2,json!({})),edit(5,2,json!({"description":null})),edit(6,2,json!({"title":"  "})),
        edit(7,2,json!({"description":"New description"}))]});
    let (_, replies) = sync_push(&router, owner, &batch).await;
    let results = replies["receipts"].as_array().unwrap();
    assert_eq!(results[0]["status"], "conflict");
    assert_eq!(results[0]["current"], receipt["current"]);
    assert_eq!(results[1]["status"], "duplicate");
    assert_eq!(results[1]["version"], 2);
    for rejected in &results[2..5] {
        assert_eq!(rejected["code"], "VALIDATION_FAILED");
    }
    assert_eq!(results[5]["status"], "applied");
    assert_eq!(
        results[5]["current"],
        json!({"id":id,"title":"After","description":"New description","revision":3,"item_count":0})
    );
    let (_, retry) = sync_push(&router, owner, &rename).await;
    assert_eq!(retry["receipts"][0]["status"], "duplicate");
    assert_eq!(retry["receipts"][0]["current"], receipt["current"]);
    let mut changed = rename.clone();
    changed["operations"][0]["payload"]["title"] = json!("Different");
    assert_eq!(
        sync_push(&router, owner, &changed).await.1["receipts"][0]["code"],
        "IDEMPOTENCY_MISMATCH"
    );

    let foreign = json!({"operations":[edit(1,3,json!({"title":"Foreign"}))]});
    let (_, denied) = sync_push(&router, bob, &foreign).await;
    assert_eq!(denied["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
    assert!(denied["receipts"][0].get("current").is_none());
    let feed = "/v1/sync/pull";
    let (_, private) = protected(&router, Method::GET, feed, Some(owner)).await;
    let changes = private["items"].as_array().unwrap();
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[1]["payload"], receipt["current"]);
    assert_eq!(changes[2]["payload"], results[5]["current"]);
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
    sqlx::query("UPDATE playlists SET deleted_at = 1 WHERE id = ?")
        .bind(id.to_string())
        .execute(&database)
        .await
        .unwrap();
    let deleted = json!({"operations":[edit(8,3,json!({"title":"After deletion"}))]});
    let (_, denied) = sync_push(&router, owner, &deleted).await;
    assert_eq!(denied["receipts"][0]["code"], "PLAYLIST_NOT_FOUND");
}

#[tokio::test]
async fn sync_creates_private_playlists_once_and_unblocks_dependent_items() {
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
    let owner = owner["access_token"].as_str().unwrap();
    sqlx::query("INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
                 SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users")
        .bind(Uuid::new_v4().to_string()).execute(&database).await.unwrap();
    let (_, bob) = login(&router, "127.0.0.1:1234", "Bob", PASSWORD, Uuid::new_v4()).await;
    let bob = bob["access_token"].as_str().unwrap();
    let [playlist, track, create_id, item_op, item] = std::array::from_fn(|_| Uuid::new_v4());
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(track.to_string())
    .execute(&database)
    .await
    .unwrap();
    let create = |key, seq, id, payload| {
        json!({"op_id":key,"local_seq":seq,"kind":"playlist_create",
        "entity_id":id,"payload":payload})
    };
    let created = create(
        create_id,
        1,
        playlist,
        json!({"title":"Offline mix","description":"Private"}),
    );
    let batch = json!({"operations":[created,{
        "op_id":item_op,"local_seq":2,"kind":"playlist_item","entity_id":playlist,
        "base_version":1,"depends_on":[create_id],
        "payload":{"action":"insert","item_id":item,"recording_id":track}
    }]});
    sqlx::query(
        "CREATE TRIGGER reject_create_receipt BEFORE INSERT ON operation_receipts
                 BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
    )
    .execute(&database)
    .await
    .unwrap();
    assert_eq!(
        sync_push(&router, owner, &batch).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let persisted: (i64, i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM playlists), (SELECT count(*) FROM playlist_receipts),
                (SELECT count(*) FROM change_log)",
    )
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(persisted, (0, 0, 0));
    sqlx::query("DROP TRIGGER reject_create_receipt")
        .execute(&database)
        .await
        .unwrap();

    let (status, response) = sync_push(&router, owner, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let first = &response["receipts"][0];
    assert_eq!(first["status"], "applied");
    assert_eq!(first["version"], 1);
    assert_eq!(response["receipts"][1]["status"], "applied");
    assert_eq!(response["receipts"][1]["version"], 2);
    let (_, retried) = sync_push(&router, owner, &batch).await;
    assert_eq!(retried["receipts"][0]["status"], "duplicate");
    assert_eq!(retried["receipts"][0]["current"], first["current"]);
    assert_eq!(retried["receipts"][1]["status"], "duplicate");
    let input = json!({"id":playlist,"title":"Offline mix","description":"Private"});
    assert_eq!(
        playlist_post(&router, owner, create_id, &input).await,
        (StatusCode::CREATED, first["current"].clone())
    );

    let mut changed = batch.clone();
    changed["operations"][0]["payload"]["title"] = json!("Another title");
    let (_, mismatch) = sync_push(&router, owner, &changed).await;
    assert_eq!(mismatch["receipts"][0]["code"], "IDEMPOTENCY_MISMATCH");
    let mut invalid = create(Uuid::new_v4(), 3, Uuid::new_v4(), json!({"title":"Mix"}));
    invalid["base_version"] = json!(1);
    let rest_id = Uuid::new_v4();
    let rest_key = Uuid::new_v4();
    let rest = playlist_post(
        &router,
        owner,
        rest_key,
        &json!({"id":rest_id,"title":"Direct mix"}),
    )
    .await;
    assert_eq!(rest.0, StatusCode::CREATED);
    let (_, mixed) = sync_push(
        &router,
        owner,
        &json!({"operations":[invalid,
            create(rest_key,4,rest_id,json!({"title":"Direct mix"})),
            create(Uuid::new_v4(),5,playlist,json!({"title":"Different mix"}))
        ]}),
    )
    .await;
    assert_eq!(mixed["receipts"][0]["code"], "VALIDATION_FAILED");
    assert_eq!(mixed["receipts"][1]["status"], "duplicate");
    assert_eq!(mixed["receipts"][1]["current"], rest.1);
    assert_eq!(mixed["receipts"][2]["status"], "conflict");
    assert_eq!(mixed["receipts"][2]["version"], 2);
    let (_, foreign) = sync_push(
        &router,
        bob,
        &json!({"operations":[batch["operations"][0].clone()]}),
    )
    .await;
    assert_eq!(foreign["receipts"][0]["status"], "conflict");
    assert!(foreign["receipts"][0].get("current").is_none());
    assert!(foreign["receipts"][0].get("version").is_none());
    let feed = "/v1/sync/pull";
    let (_, private) = protected(&router, Method::GET, feed, Some(owner)).await;
    let changes = private["items"].as_array().unwrap();
    assert_eq!(changes.len(), 3);
    assert_eq!(changes[0]["payload"], first["current"]);
    assert_eq!(changes[1]["version"], 2);
    assert_eq!(
        protected(&router, Method::GET, feed, Some(bob)).await.1["items"],
        json!([])
    );
    sqlx::query("UPDATE playlists SET deleted_at = 1 WHERE id = ?")
        .bind(rest_id.to_string())
        .execute(&database)
        .await
        .unwrap();
    let (_, tombstoned) = sync_push(
        &router,
        owner,
        &json!({"operations":[
            create(Uuid::new_v4(),6,rest_id,json!({"title":"Direct mix"}))
        ]}),
    )
    .await;
    assert_eq!(tombstoned["receipts"][0]["status"], "conflict");
    assert!(tombstoned["receipts"][0].get("current").is_none());
    assert_eq!(
        protected(
            &router,
            Method::GET,
            &format!("/v1/me/playlists/{rest_id}"),
            Some(owner)
        )
        .await
        .0,
        StatusCode::NOT_FOUND
    );
}

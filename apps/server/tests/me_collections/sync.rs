use super::*;

#[tokio::test]
async fn sync_push_converges_saved_collections() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    seed_catalog(&database).await;
    let (_, owner) = login(&router, "Владелец", PASSWORD, Uuid::new_v4()).await;
    let owner = owner["access_token"].as_str().unwrap();

    let [save_id, again_id, stale_id, missing_id] = std::array::from_fn(|_| Uuid::new_v4());
    let batch = json!({"operations": [
        {"op_id": save_id, "local_seq": 1, "kind": "save_album", "entity_id": GROUP_ONE,
         "base_version": 0, "payload": { "active": true }},
        {"op_id": Uuid::new_v4(), "local_seq": 2, "kind": "follow_artist", "entity_id": ARTIST_A,
         "base_version": 0, "payload": { "active": true }},
        {"op_id": again_id, "local_seq": 3, "kind": "save_album", "entity_id": GROUP_ONE,
         "base_version": 0, "payload": { "active": true }},
        {"op_id": stale_id, "local_seq": 4, "kind": "save_album", "entity_id": GROUP_ONE,
         "base_version": 0, "payload": { "active": false }},
        {"op_id": missing_id, "local_seq": 5, "kind": "save_album", "entity_id": Uuid::new_v4().to_string(),
         "base_version": 0, "payload": { "active": true }},
    ]});
    let (status, receipts) = sync_push(&router, owner, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let receipts = receipts["receipts"].as_array().unwrap().clone();
    assert_eq!(receipts[0]["status"], "applied");
    assert_eq!(receipts[0]["version"], 1);
    assert_eq!(receipts[0]["current"]["entity_id"], GROUP_ONE);
    assert_eq!(receipts[0]["current"]["active"], true);
    assert_eq!(receipts[1]["status"], "applied");
    assert_eq!(receipts[1]["version"], 1);
    assert_eq!(receipts[1]["current"]["artist"]["id"], ARTIST_A);
    assert_eq!(receipts[2]["status"], "duplicate");
    assert_eq!(receipts[3]["status"], "conflict");
    assert_eq!(receipts[3]["code"], "SYNC_CONFLICT");
    assert_eq!(receipts[3]["current"]["version"], 1);
    assert_eq!(receipts[4]["status"], "rejected");
    assert_eq!(receipts[4]["code"], "RELEASE_NOT_FOUND");

    // Resending the whole batch replays stored receipts; applied turns into duplicate.
    let (status, replay) = sync_push(&router, owner, &batch).await;
    assert_eq!(status, StatusCode::OK);
    let replayed = replay["receipts"].as_array().unwrap().clone();
    assert_eq!(replayed.len(), receipts.len());
    for (index, receipt) in replayed.iter().enumerate() {
        assert_eq!(receipt["op_id"], receipts[index]["op_id"]);
        assert_eq!(receipt["current"], receipts[index]["current"]);
        assert_eq!(receipt.get("code"), receipts[index].get("code"));
    }
    assert_eq!(replayed[0]["status"], "duplicate");
    assert_eq!(replayed[1]["status"], "duplicate");
    assert_eq!(replayed[2]["status"], "duplicate");
    assert_eq!(replayed[3]["status"], "conflict");
    assert_eq!(replayed[4]["status"], "rejected");

    // The offline changes are visible over the online endpoints and feed.
    let (_, page) = protected(&router, Method::GET, "/v1/me/albums", Some(owner)).await;
    assert_eq!(page["items"][0]["entity_id"], GROUP_ONE);
    let (_, page) = protected(&router, Method::GET, "/v1/me/artists", Some(owner)).await;
    assert_eq!(page["items"][0]["entity_id"], ARTIST_A);
    assert_eq!(page["items"][0]["artist"], receipts[1]["current"]["artist"]);

    let (_, feed) = protected(&router, Method::GET, "/v1/sync/pull", Some(owner)).await;
    let kinds: Vec<&str> = feed["items"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| item["kind"].as_str().unwrap())
        .collect();
    assert_eq!(kinds, ["save_album", "follow_artist"]);
    assert_eq!(feed["items"][0]["payload"], receipts[0]["current"]);
    assert_eq!(feed["items"][1]["payload"], receipts[1]["current"]);

    let other = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         SELECT ?, 'Bob', 'bob', password_hash, 'user', 'active', 1, 0, 0 FROM users",
    )
    .bind(other.to_string())
    .execute(&database)
    .await
    .unwrap();
    let (_, outsider) = login(&router, "Bob", PASSWORD, Uuid::new_v4()).await;
    let outsider = outsider["access_token"].as_str().unwrap();
    let (status, error) = set_saved(
        &router,
        &format!("/v1/me/albums/{GROUP_ONE}"),
        outsider,
        Some(Uuid::new_v4()),
        &json!({ "active": false, "base_version": 1 }),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(error["params"]["current"]["version"], 0);
    let (_, feed) = protected(&router, Method::GET, "/v1/sync/pull", Some(outsider)).await;
    assert_eq!(feed["items"], json!([]));
    database.close().await;
}

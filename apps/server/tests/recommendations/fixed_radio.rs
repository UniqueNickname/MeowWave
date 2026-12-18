use axum::{
    http::{Method, StatusCode},
    Router,
};
use serde_json::{json, Value};
use uuid::Uuid;

use super::{
    fixtures::{recording_id, seed_catalog},
    helpers::item_ids,
    support::{call, login, setup, user_id},
};

const ARTIST: &str = "4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01";
const OTHER: &str = "78672370-0e6e-4e40-9fd8-cca399dd1b0f";
const PATH: &str = "/v1/me/recommendations/streams";

async fn start(router: &Router, token: &str, key: Uuid, payload: &Value) -> Value {
    let (status, body) = call(
        router,
        Method::POST,
        PATH,
        Some(token),
        Some(key),
        Some(payload.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{body}");
    body
}

#[tokio::test]
async fn full_snapshot_is_shared_across_devices_and_keeps_active_queue_pinned() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let dev1 = Uuid::new_v4();
    let dev2 = Uuid::new_v4();
    let a = login(&router, "Владелец", dev1).await;
    let b = login(&router, "Владелец", dev2).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &dev1.to_string()).await;
    sqlx::raw_sql(
        "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i+1 FROM n WHERE i<64)
         INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,explicit,added_at, revision)
            SELECT printf('20000000-0000-4000-8000-%012d',i),printf('Radio track %d',i),
                   printf('radio %d',i),120000,'master',0,1,1 FROM n;
         INSERT INTO recording_credits(recording_id,position,artist_id,role)
            SELECT id,0,'4f2f6d9c-9a1f-4d1e-9d3e-0a1b2c3d4e01','credited'
            FROM recordings WHERE id LIKE '20000000-0000-4000-8000-%';",
    ).execute(&db).await.unwrap();

    let payload = json!({"kind":"radio","seed_kind":"artist","seed_id":ARTIST});
    let first_key = Uuid::new_v4();
    let first = start(&router, &a, first_key, &payload).await;
    let ordered = item_ids(first["items"].as_array().unwrap());
    assert_eq!(ordered.len(), 50);
    assert_eq!(
        ordered
            .iter()
            .collect::<std::collections::HashSet<_>>()
            .len(),
        50
    );
    assert_eq!(first["state"], "ready");
    let same = start(&router, &b, Uuid::new_v4(), &payload).await;
    assert_eq!(item_ids(same["items"].as_array().unwrap()), ordered);
    assert_eq!(same["station_id"], first["station_id"]);
    assert_eq!(same["snapshot_revision"], 1);
    assert!(first["snapshot_updated_at"].is_string());
    assert_eq!(first["snapshot_updated_at"], same["snapshot_updated_at"]);

    // A settings save neither changes the opened station nor queues a refresh.
    const SETTINGS: &str = "/v1/admin/recommendation-settings";
    let (status, settings) = call(&router, Method::GET, SETTINGS, Some(&a), None, None).await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let mut config = settings["config"].clone();
    config["generation"] = settings["effective_generation"].clone();
    config["generation"]["radio_size"] = json!(5);
    let (status, saved) = call(
        &router,
        Method::PUT,
        SETTINGS,
        Some(&a),
        Some(Uuid::new_v4()),
        Some(json!({"action":"save","version":settings["version"],"config":config})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let still_current = start(&router, &a, Uuid::new_v4(), &payload).await;
    assert_eq!(still_current["snapshot_revision"], 1);
    assert_eq!(
        item_ids(still_current["items"].as_array().unwrap()),
        ordered
    );
    let refresh =
        json!({"kind":"radio","seed_kind":"artist","seed_id":ARTIST,"refresh_radio":true});
    let updated = start(&router, &b, Uuid::new_v4(), &refresh).await;
    assert_eq!(updated["station_id"], first["station_id"]);
    assert_eq!(updated["snapshot_revision"], 2);
    assert_eq!(updated["target_size"], 5);
    assert_eq!(updated["items"].as_array().unwrap().len(), 5);
    let retry = start(&router, &a, first_key, &payload).await;
    assert_eq!(
        retry, first,
        "the original receipt still identifies the old queue"
    );

    let save_url = format!(
        "/v1/me/recommendations/radios/{}/snapshots/1/playlist",
        first["station_id"].as_str().unwrap()
    );
    // Like state follows the account, not the frozen request receipt.
    let first_id = ordered.first().unwrap();
    assert_eq!(first["radio_likes"][first_id]["active"], false);
    let (liked, response) = call(
        &router,
        Method::PUT,
        &format!("/v1/me/likes/{first_id}"),
        Some(&a),
        Some(Uuid::new_v4()),
        Some(json!({"active":true,"base_version":0})),
    )
    .await;
    assert_eq!(liked, StatusCode::OK, "{response}");
    let replay = start(&router, &a, first_key, &payload).await;
    let mut frozen = replay.clone();
    frozen["radio_likes"] = first["radio_likes"].clone();
    assert_eq!(
        frozen, first,
        "only the account's live like state may differ across a replay"
    );
    assert_eq!(replay["radio_likes"][first_id]["active"], true);
    assert_eq!(replay["radio_likes"][first_id]["version"], 1);
    assert!(
        replay["radio_likes"][first_id]["recording_revision"]
            .as_i64()
            .unwrap()
            >= 1
    );

    let save_key = Uuid::new_v4();
    let save = json!({"title":"Fixed radio copy"});
    let (status, playlist) = call(
        &router,
        Method::POST,
        &save_url,
        Some(&b),
        Some(save_key),
        Some(save.clone()),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{playlist}");
    let (status, replayed) = call(
        &router,
        Method::POST,
        &save_url,
        Some(&b),
        Some(save_key),
        Some(save),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(replayed["id"], playlist["id"]);
    assert_eq!(playlist["item_count"], 50);
    assert_eq!(
        playlist["revision"], 2,
        "the full copy publishes one populated revision"
    );
    let copied: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM playlist_items WHERE playlist_id=? ORDER BY order_key",
    )
    .bind(playlist["id"].as_str().unwrap())
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(
        copied, ordered,
        "saving pins the previously opened revision, not the latest one"
    );

    let url = format!("{}/{}/next", PATH, first["id"].as_str().unwrap());
    let (status, ended) = call(
        &router,
        Method::POST,
        &url,
        Some(&a),
        Some(Uuid::new_v4()),
        Some(json!({"expected_revision":1,"count":5})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(ended["state"], "exhausted");
    assert_eq!(ended["snapshot_revision"], 1);
    let (count, issued): (i64, i64) = sqlx::query_as(
        "SELECT (SELECT count(*) FROM radio_station_snapshots),
                (SELECT json_array_length(issued) FROM recommendation_streams WHERE id=?)",
    )
    .bind(first["id"].as_str().unwrap())
    .fetch_one(&db)
    .await
    .unwrap();
    assert_eq!((count, issued), (2, 50));

    // Age the generated snapshot under a fixed calendar offset without
    // changing its immutable membership, receipt or saved playlist.
    sqlx::query("UPDATE radio_station_snapshots SET generated_at=generated_at-345600000 WHERE station_id=? AND revision=2")
        .bind(first["station_id"].as_str().unwrap()).execute(&db).await.unwrap();
    let lazy = start(&router, &a, Uuid::new_v4(), &payload).await;
    assert_eq!(lazy["snapshot_revision"], 3);
    assert_eq!(lazy["snapshot_refresh_reason"], "lazy_due");
    assert_eq!(lazy["snapshot_stale"], false);
    assert!(lazy["snapshot_next_due_at"].is_string());
    let next_open = start(&router, &b, Uuid::new_v4(), &payload).await;
    assert_eq!(next_open["snapshot_revision"], 3);
    assert_eq!(next_open["items"], lazy["items"]);
    let saved_again: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM playlist_items WHERE playlist_id=? ORDER BY order_key",
    )
    .bind(playlist["id"].as_str().unwrap())
    .fetch_all(&db)
    .await
    .unwrap();
    assert_eq!(saved_again, ordered);
    assert_eq!(start(&router, &a, first_key, &payload).await, replay);
}

#[tokio::test]
async fn missing_or_same_named_artist_does_not_borrow_another_identity() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let dev = Uuid::new_v4();
    let token = login(&router, "Владелец", dev).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &dev.to_string()).await;
    sqlx::query(
        "INSERT INTO artists (id,name,sort_key,country,created_at) VALUES (?,'Aria','aria',NULL,1)",
    )
    .bind(OTHER)
    .execute(&db)
    .await
    .unwrap();
    let first = start(
        &router,
        &token,
        Uuid::new_v4(),
        &json!({"kind":"radio","seed_kind":"artist","seed_id":OTHER}),
    )
    .await;
    assert_eq!(first["state"], "exhausted");
    assert_eq!(first["snapshot_revision"], 1);
    assert!(first["items"].as_array().unwrap().is_empty());
    let (status, missing) = call(
        &router,
        Method::POST,
        PATH,
        Some(&token),
        Some(Uuid::new_v4()),
        Some(json!({"kind":"radio","seed_kind":"artist","seed_id":Uuid::new_v4()})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(missing["code"], "ARTIST_NOT_FOUND");
}

#[tokio::test]
async fn legacy_station_id_survives_a_recording_redirect_and_failed_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let (db, router) = setup(dir.path()).await;
    let dev = Uuid::new_v4();
    let token = login(&router, "Владелец", dev).await;
    let owner = user_id(&db, "Владелец").await;
    seed_catalog(&db, &owner, &dev.to_string()).await;
    let alias = recording_id(41);
    let canonical = recording_id(40);
    let station = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO radio_stations(id,user_id,seed_kind,seed_id,config_version,created_at,updated_at)
        VALUES (?,?,'recording',?,'legacy',1,1)").bind(&station).bind(&owner).bind(&alias)
        .execute(&db).await.unwrap();
    sqlx::query("UPDATE recordings SET merged_to=? WHERE id=?")
        .bind(&canonical)
        .bind(&alias)
        .execute(&db)
        .await
        .unwrap();
    let payload = json!({"kind":"radio","seed_kind":"recording","seed_id":alias});
    let first = start(&router, &token, Uuid::new_v4(), &payload).await;
    assert_eq!(first["station_id"], station);
    assert_eq!(first["items"][0]["recording_id"], canonical);
    assert!(first["items"]
        .as_array()
        .unwrap()
        .iter()
        .all(|x| x["recording_id"] != alias));
    sqlx::query(
        "CREATE TRIGGER fail_next_radio BEFORE INSERT ON radio_station_snapshots
          BEGIN SELECT RAISE(ABORT,'synth failure'); END",
    )
    .execute(&db)
    .await
    .unwrap();
    let (status,_)=call(&router,Method::POST,PATH,Some(&token),Some(Uuid::new_v4()),
        Some(json!({"kind":"radio","seed_kind":"recording","seed_id":canonical,"refresh_radio":true}))).await;
    assert!(status.is_server_error());
    let reopened = start(&router, &token, Uuid::new_v4(), &payload).await;
    assert_eq!(reopened["snapshot_revision"], 1);
    assert_eq!(reopened["items"], first["items"]);
}

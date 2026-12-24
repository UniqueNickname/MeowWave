use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Method, Request, StatusCode},
};
use serde_json::json;
use std::net::SocketAddr;
use tower::ServiceExt;
use uuid::Uuid;

use super::support::{login, playlist_post, protected, setup, snapshot_post, sync_push, PASSWORD};

#[tokio::test]
async fn playlist_cover_is_a_private_versioned_track_reference() {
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
    let response = router
        .clone()
        .oneshot(
            Request::post("/v1/auth/login")
                .header(header::CONTENT_TYPE, "application/json")
                .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()))
                .body(Body::from(
                    json!({"username":"Владелец","password":PASSWORD,
                        "device":{"id":Uuid::new_v4(),"name":"Android cover test","platform":"android",
                            "installation_id":Uuid::new_v4()}})
                    .to_string(),
                ))
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    let peer: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 65536).await.unwrap()).unwrap();
    let owner = owner["access_token"].as_str().unwrap();
    let peer = peer["access_token"].as_str().unwrap();
    let [playlist, recording, unrelated, item, first, first_item] =
        std::array::from_fn(|_| Uuid::new_v4());
    assert_eq!(
        playlist_post(
            &router,
            owner,
            Uuid::new_v4(),
            &json!({"id":playlist,"title":"Mix"}),
        )
        .await
        .0,
        StatusCode::CREATED
    );
    for id in [recording, unrelated, first] {
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             VALUES (?, 'Track', 'track', 'original', 0, 1)",
        )
        .bind(id.to_string())
        .execute(&database)
        .await
        .unwrap();
    }
    let op = |seq, kind, version, payload| {
        json!({"op_id":Uuid::new_v4(),"local_seq":seq,"kind":kind,
            "entity_id":playlist,"base_version":version,"payload":payload})
    };
    let insert = json!({"operations":[op(1,"playlist_item",1,
        json!({"action":"insert","item_id":item,"recording_id":recording}))]});
    let (_, inserted) = sync_push(&router, owner, &insert).await;
    assert_eq!(inserted["receipts"][0]["version"], 2);
    assert_eq!(
        inserted["receipts"][0]["current"]["cover_tracks"],
        json!([recording])
    );

    let insert_first = json!({"operations":[op(2,"playlist_item",2,
        json!({"action":"insert","item_id":first_item,"recording_id":first}))]});
    let (_, inserted) = sync_push(&router, owner, &insert_first).await;
    assert_eq!(inserted["receipts"][0]["version"], 3);
    let (_, snapshot) = snapshot_post(&router, peer, Uuid::new_v4()).await;
    let invalid = json!({"operations":[op(3,"playlist_edit",3,json!({"cover":unrelated}))]});
    let (_, invalid) = sync_push(&router, owner, &invalid).await;
    assert_eq!(invalid["receipts"][0]["code"], "VALIDATION_FAILED");
    let local_path =
        json!({"operations":[op(4,"playlist_edit",3,json!({"cover":"file:///local.png"}))]});
    let (_, invalid) = sync_push(&router, owner, &local_path).await;
    assert_eq!(invalid["receipts"][0]["code"], "VALIDATION_FAILED");
    let edit = json!({"operations":[op(5,"playlist_edit",3,json!({"cover":recording}))]});
    let (_, edited) = sync_push(&router, owner, &edit).await;
    assert_eq!(edited["receipts"][0]["status"], "applied");
    assert_eq!(edited["receipts"][0]["version"], 4);
    let path = format!("/v1/me/playlists/{playlist}");
    let (_, remote) = protected(&router, Method::GET, &path, Some(peer)).await;
    assert_eq!(remote["cover"], json!(recording));
    assert_eq!(remote["cover_tracks"].as_array().unwrap().len(), 2);
    let pull = format!(
        "/v1/sync/pull?cursor={}",
        snapshot["snapshot_cursor"].as_str().unwrap()
    );
    let (status, delta) = protected(&router, Method::GET, &pull, Some(peer)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(delta["items"].as_array().unwrap().iter().any(|change| {
        change["kind"] == "playlist"
            && change["payload"]["cover"] == json!(recording)
            && change["payload"]["revision"] == 4
    }));
    let (_, fresh) = snapshot_post(&router, peer, Uuid::new_v4()).await;
    let snapshot_path = format!(
        "/v1/sync/snapshots/{}?limit=250",
        fresh["id"].as_str().unwrap()
    );
    let (status, snapshot_page) = protected(&router, Method::GET, &snapshot_path, Some(peer)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(snapshot_page["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(
            |change| change["kind"] == "playlist" && change["payload"]["cover"] == json!(recording)
        ));
    let (_, replay) = sync_push(&router, owner, &edit).await;
    assert_eq!(replay["receipts"][0]["status"], "duplicate");

    let reset = json!({"operations":[op(6,"playlist_edit",4,json!({"cover":"auto"}))]});
    let (_, reset) = sync_push(&router, owner, &reset).await;
    assert_eq!(reset["receipts"][0]["status"], "applied");
    let (_, remote) = protected(&router, Method::GET, &path, Some(peer)).await;
    assert_eq!(remote["cover"], "auto");
    assert_eq!(remote["cover_tracks"].as_array().unwrap().len(), 2);
}

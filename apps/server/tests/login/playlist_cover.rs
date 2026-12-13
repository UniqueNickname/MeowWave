use axum::http::{Method, StatusCode};
use serde_json::json;
use uuid::Uuid;

use super::support::{login, playlist_post, protected, setup, sync_push, PASSWORD};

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
    let [playlist, recording, unrelated, item] = std::array::from_fn(|_| Uuid::new_v4());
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
    for id in [recording, unrelated] {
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

    let invalid = json!({"operations":[op(2,"playlist_edit",2,json!({"cover":unrelated}))]});
    let (_, invalid) = sync_push(&router, owner, &invalid).await;
    assert_eq!(invalid["receipts"][0]["code"], "VALIDATION_FAILED");
    let edit = json!({"operations":[op(3,"playlist_edit",2,json!({"cover":recording}))]});
    let (_, edited) = sync_push(&router, owner, &edit).await;
    assert_eq!(edited["receipts"][0]["status"], "applied");
    assert_eq!(edited["receipts"][0]["version"], 3);
    let path = format!("/v1/me/playlists/{playlist}");
    let (_, remote) = protected(&router, Method::GET, &path, Some(peer)).await;
    assert_eq!(remote["cover"], json!(recording));
    assert_eq!(remote["cover_tracks"], json!([recording]));
    let (_, replay) = sync_push(&router, owner, &edit).await;
    assert_eq!(replay["receipts"][0]["status"], "duplicate");

    let reset = json!({"operations":[op(4,"playlist_edit",3,json!({"cover":"auto"}))]});
    let (_, reset) = sync_push(&router, owner, &reset).await;
    assert_eq!(reset["receipts"][0]["status"], "applied");
    let (_, remote) = protected(&router, Method::GET, &path, Some(peer)).await;
    assert_eq!(remote["cover"], "auto");
    assert_eq!(remote["cover_tracks"], json!([recording]));
}

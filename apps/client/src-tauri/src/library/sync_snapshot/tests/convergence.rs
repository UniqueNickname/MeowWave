use crate::library::profile_db::migrations;
use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use axum::{
    body::to_bytes,
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::IntoResponse,
    Json,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use tokio::net::TcpListener;

use super::{json, update, AuthClient, AuthError, Uuid, Value};
use crate::{auth::ConnectInput, library::playlists};

#[tokio::test]
async fn offline_playlist_converges_on_two_devices_after_a_lost_receipt() {
    let directory = tempfile::tempdir().unwrap();
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let username = "Owner";
    let password = "Synthetic integration password";
    bootstrap_admin(&database, username, password)
        .await
        .unwrap();

    let offline = Arc::new(AtomicBool::new(false));
    let lose_receipt = Arc::new(AtomicBool::new(true));
    let router = auth_router(database.clone(), &directory.path().join("offline-key"))
        .await
        .unwrap()
        .layer(middleware::from_fn({
            let offline = offline.clone();
            let lose_receipt = lose_receipt.clone();
            move |request: Request, next: Next| {
                let offline = offline.clone();
                let lose_receipt = lose_receipt.clone();
                async move {
                    if offline.load(Ordering::Relaxed) {
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    let is_push = request.uri().path() == "/v1/sync/push";
                    let response = next.run(request).await;
                    // Fail the delivery after the real server has committed the push.
                    if is_push
                        && response.status().is_success()
                        && lose_receipt.swap(false, Ordering::Relaxed)
                    {
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    response
                }
            }
        }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let first_root = directory.path().join("first-device");
    let first = AuthClient::new(first_root.clone()).unwrap();
    let second = AuthClient::new(directory.path().join("second-device")).unwrap();
    let credentials = || ConnectInput {
        server_url: origin.clone(),
        username: username.into(),
        password: password.into(),
        invite: None,
        desktop_enrollment: None,
    };
    let first_user = first.connect(credentials()).await.unwrap();
    let second_user = second.connect(credentials()).await.unwrap();
    assert_eq!(first_user.id, second_user.id);
    assert_ne!(
        first.lock_session().await.as_ref().unwrap().device,
        second.lock_session().await.as_ref().unwrap().device
    );
    update(&first, Uuid::new_v4()).await.unwrap();
    update(&second, Uuid::new_v4()).await.unwrap();

    offline.store(true, Ordering::Relaxed);
    let playlist = Uuid::new_v4();
    let operation = Uuid::new_v4();
    let card = json!({"id":playlist,"title":"Offline mix"});
    let pending = playlists::create_playlist(
        &first,
        serde_json::from_value(card).unwrap(),
        operation,
        false,
    )
    .await
    .unwrap();
    assert_eq!(
        serde_json::to_value(pending).unwrap()["creation_status"],
        "pending"
    );
    drop(first);
    let first = AuthClient::new(first_root).unwrap();
    assert_eq!(
        playlist_page(&first).await["items"][0]["creation_status"],
        "pending"
    );
    assert_eq!(playlist_page(&second).await["items"], json!([]));

    offline.store(false, Ordering::Relaxed);
    let sync_id = Uuid::new_v4();
    assert_eq!(
        update(&first, sync_id).await,
        Err(AuthError::ServiceUnavailable)
    );
    update(&second, Uuid::new_v4()).await.unwrap();
    offline.store(true, Ordering::Relaxed);
    let expected = json!([{"id":playlist,"title":"Offline mix","revision":1,"item_count":0}]);
    assert_eq!(playlist_page(&second).await["items"], expected);
    assert_eq!(
        playlist_page(&first).await["items"][0]["creation_status"],
        "pending"
    );

    offline.store(false, Ordering::Relaxed);
    update(&first, sync_id).await.unwrap();
    update(&second, Uuid::new_v4()).await.unwrap();
    offline.store(true, Ordering::Relaxed);
    for client in [&first, &second] {
        let page = playlist_page(client).await;
        assert_eq!(page["cached"], true);
        assert_eq!(page["items"], expected);
    }

    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    database.close().await;
}

async fn playlist_page(client: &AuthClient) -> Value {
    serde_json::to_value(playlists::read_playlist_page(client, None).await.unwrap()).unwrap()
}

#[tokio::test]
async fn listening_journal_replays_after_lost_receipt_and_keeps_other_device_pending() {
    use super::profile_path;
    use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};

    let directory = tempfile::tempdir().unwrap();
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let username = "Owner";
    let password = "Synthetic integration password";
    bootstrap_admin(&database, username, password)
        .await
        .unwrap();
    let lose_receipt = Arc::new(AtomicBool::new(true));
    let unsupported = Arc::new(AtomicBool::new(true));
    let router = auth_router(database.clone(), &directory.path().join("offline-key"))
        .await
        .unwrap()
        .layer(middleware::from_fn({
            let unsupported = unsupported.clone();
            move |request: Request, next: Next| {
                let lose_receipt = lose_receipt.clone();
                let unsupported = unsupported.clone();
                async move {
                    let push = request.uri().path() == "/v1/sync/push";
                    if push && unsupported.load(Ordering::Relaxed) {
                        let body = to_bytes(request.into_body(), 512 * 1024).await.unwrap();
                        let request: Value = serde_json::from_slice(&body).unwrap();
                        let receipts: Vec<_> = request["operations"].as_array().unwrap().iter()
                            .map(|op| json!({"op_id":op["op_id"],"status":"rejected","code":"SYNC_OPERATION_UNSUPPORTED"}))
                            .collect();
                        return Json(json!({"receipts":receipts})).into_response();
                    }
                    let response = next.run(request).await;
                    if push
                        && response.status().is_success()
                        && lose_receipt.swap(false, Ordering::Relaxed)
                    {
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    response
                }
            }
        }));
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let root = directory.path().join("device");
    let client = AuthClient::new(root.clone()).unwrap();
    let account = client
        .connect(ConnectInput {
            server_url: origin.clone(),
            username: username.into(),
            password: password.into(),
            invite: None,
            desktop_enrollment: None,
        })
        .await
        .unwrap();
    let (origin, device) = {
        let current = client.lock_session().await;
        let session = current.as_ref().unwrap();
        (session.origin.clone(), session.device)
    };
    let recording = Uuid::new_v4();
    sqlx::query(
        "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
                 VALUES (?, 'Track', 'track', 'original', 0, 1)",
    )
    .bind(recording.to_string())
    .execute(&database)
    .await
    .unwrap();

    let path = profile_path(&root, &origin, account.id).unwrap();
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    let mut legacy = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(&path)
            .create_if_missing(true),
    )
    .await
    .unwrap();
    migrations().run_to(17, &mut legacy).await.unwrap();
    let first = seed_event(&mut legacy, device, recording).await;
    let other = seed_event(&mut legacy, Uuid::new_v4(), recording).await;
    legacy.close().await.unwrap();

    let sync_id = Uuid::new_v4();
    // The first update runs local migrations and several requests on the CI runner.
    tokio::time::timeout(std::time::Duration::from_secs(60), update(&client, sync_id))
        .await
        .expect("initial journal sync did not finish within one minute")
        .unwrap();
    let mut local = super::super::open_database(&path).await.unwrap();
    assert_eq!(
        event_pending(&mut local, first).await,
        (true, Some("pending".to_owned()))
    );
    unsupported.store(false, Ordering::Relaxed);
    assert_eq!(
        update(&client, sync_id).await,
        Err(AuthError::ServiceUnavailable)
    );
    assert_eq!(
        event_pending(&mut local, first).await,
        (true, Some("pending".to_owned()))
    );
    assert_eq!(
        event_pending(&mut local, other).await,
        (true, Some("pending".to_owned()))
    );
    let second = seed_event(&mut local, device, recording).await;
    let rejected = seed_event(&mut local, device, Uuid::new_v4()).await;
    assert_eq!(
        event_pending(&mut local, second).await,
        (true, Some("pending".to_owned()))
    );

    drop(client);
    let client = AuthClient::new(root).unwrap();
    sqlx::raw_sql(
        "CREATE TABLE rejected_listening_ack (event_id TEXT PRIMARY KEY);
         CREATE TRIGGER reject_listening_ack BEFORE UPDATE OF pending ON playback_journal
         WHEN EXISTS (SELECT 1 FROM rejected_listening_ack WHERE event_id = NEW.event_id)
         BEGIN SELECT RAISE(ABORT, 'fixture'); END;",
    )
    .execute(&mut local)
    .await
    .unwrap();
    sqlx::query("INSERT INTO rejected_listening_ack VALUES (?)")
        .bind(second.to_string())
        .execute(&mut local)
        .await
        .unwrap();
    assert_eq!(
        update(&client, sync_id).await,
        Err(AuthError::SyncStorageUnavailable)
    );
    assert_eq!(
        event_pending(&mut local, first).await,
        (true, Some("pending".to_owned()))
    );
    assert_eq!(
        event_pending(&mut local, second).await,
        (true, Some("pending".to_owned()))
    );
    sqlx::query("DROP TRIGGER reject_listening_ack")
        .execute(&mut local)
        .await
        .unwrap();
    assert_eq!(
        update(&client, sync_id).await,
        Err(AuthError::OutboxConflict)
    );
    assert_eq!(event_pending(&mut local, first).await, (false, None));
    assert_eq!(event_pending(&mut local, second).await, (false, None));
    assert_eq!(
        event_pending(&mut local, rejected).await,
        (true, Some("conflict".to_owned()))
    );
    assert_eq!(
        event_pending(&mut local, other).await,
        (true, Some("pending".to_owned()))
    );
    let saved: Vec<String> = sqlx::query_scalar("SELECT event_id FROM listening_events")
        .fetch_all(&database)
        .await
        .unwrap();
    assert_eq!(saved.len(), 2);
    assert!(saved.contains(&first.to_string()));
    assert!(saved.contains(&second.to_string()));
    let receipt: String = sqlx::query_scalar(
        "SELECT json_extract(result,'$.status') FROM operation_receipts WHERE op_id = ?",
    )
    .bind(first.to_string())
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!(receipt, "applied");

    local.close().await.unwrap();
    server.abort();
    assert!(server.await.unwrap_err().is_cancelled());
    database.close().await;
}

async fn seed_event(database: &mut sqlx::SqliteConnection, device: Uuid, recording: Uuid) -> Uuid {
    let event = Uuid::new_v4();
    let attempt = Uuid::new_v4();
    let payload = json!({"event_id":event,"attempt_id":attempt,"recording_id":recording,"seq":1,
        "kind":"start","occurred_at":"2026-01-01T00:00:00Z","played_ms":100,"position_ms":100,
        "ranges":[{"start_ms":0,"end_ms":100}],"speed":1,"context":{"kind":"track"}});
    sqlx::query(
        "INSERT INTO playback_journal (event_id,attempt_id,device_id,seq,payload,wall_at)
                 VALUES (?, ?, ?, 1, ?, 0)",
    )
    .bind(event.to_string())
    .bind(attempt.to_string())
    .bind(device.to_string())
    .bind(payload.to_string())
    .execute(database)
    .await
    .unwrap();
    event
}

async fn event_pending(
    database: &mut sqlx::SqliteConnection,
    event: Uuid,
) -> (bool, Option<String>) {
    sqlx::query_as(
        "SELECT j.pending, o.state FROM playback_journal j
                    LEFT JOIN outbox o ON j.event_id = o.op_id WHERE j.event_id = ?",
    )
    .bind(event.to_string())
    .fetch_one(database)
    .await
    .unwrap()
}

#[path = "radio_playlist_deletion.rs"]
mod radio_playlist_deletion;

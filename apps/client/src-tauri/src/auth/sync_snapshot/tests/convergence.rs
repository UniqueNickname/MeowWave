use std::{
    net::SocketAddr,
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
};

use axum::{
    extract::Request,
    http::StatusCode,
    middleware::{self, Next},
    response::IntoResponse,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use tokio::net::TcpListener;

use super::{json, update, AuthClient, AuthError, Uuid, Value};
use crate::auth::{playlists, ConnectInput};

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
    };
    let first_user = first.connect(credentials()).await.unwrap();
    let second_user = second.connect(credentials()).await.unwrap();
    assert_eq!(first_user.id, second_user.id);
    assert_ne!(
        first.session.lock().await.as_ref().unwrap().device,
        second.session.lock().await.as_ref().unwrap().device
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

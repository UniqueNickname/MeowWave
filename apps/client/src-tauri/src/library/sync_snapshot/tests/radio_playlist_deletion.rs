use super::*;
use crate::{
    auth::api,
    library::profile_db::{open_database as open_projection, profile_path},
};

const STREAMS: &str = "v1/me/recommendations/streams";

async fn post(client: &AuthClient, path: &str, body: Value) -> Value {
    let mut current = client.lock_session().await;
    let session = current.as_mut().unwrap();
    let operation = Uuid::new_v4().to_string();
    session
        .request_sync_json(client, path, 512 * 1024, |url| {
            client
                .http
                .post(url)
                .header("Idempotency-Key", &operation)
                .json(&body)
        })
        .await
        .unwrap()
}

const USERNAME: &str = "Owner";
const PASSWORD: &str = "Synthetic radio playlist password";

struct Service {
    directory: tempfile::TempDir,
    database: sqlx::SqlitePool,
    origin: String,
    offline: Arc<AtomicBool>,
    server: tokio::task::JoinHandle<()>,
}

async fn service(drop_first_push: bool) -> Service {
    let directory = tempfile::tempdir().unwrap();
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    bootstrap_admin(&database, USERNAME, PASSWORD)
        .await
        .unwrap();
    let offline = Arc::new(AtomicBool::new(false));
    let lose_delete_receipt = Arc::new(AtomicBool::new(drop_first_push));
    let router = auth_router(database.clone(), &directory.path().join("offline-key"))
        .await
        .unwrap()
        .layer(middleware::from_fn({
            let offline = offline.clone();
            let lose_delete_receipt = lose_delete_receipt.clone();
            move |request: Request, next: Next| {
                let offline = offline.clone();
                let lose_delete_receipt = lose_delete_receipt.clone();
                async move {
                    if offline.load(Ordering::Relaxed) {
                        return StatusCode::SERVICE_UNAVAILABLE.into_response();
                    }
                    let push = request.uri().path() == "/v1/sync/push";
                    let response = next.run(request).await;
                    if push
                        && response.status().is_success()
                        && lose_delete_receipt.swap(false, Ordering::Relaxed)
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
    Service {
        directory,
        database,
        origin,
        offline,
        server,
    }
}

impl Service {
    async fn client(&self, label: &str) -> (AuthClient, Uuid) {
        let client = AuthClient::new(self.directory.path().join(label)).unwrap();
        let user = client
            .connect(ConnectInput {
                server_url: self.origin.clone(),
                username: USERNAME.into(),
                password: PASSWORD.into(),
                invite: None,
                desktop_enrollment: None,
            })
            .await
            .unwrap();
        (client, user.id)
    }

    async fn stop(self) {
        self.server.abort();
        assert!(self.server.await.unwrap_err().is_cancelled());
        self.database.close().await;
    }
}

async fn seed_recording(database: &sqlx::SqlitePool) -> Uuid {
    let recording = Uuid::new_v4();
    let artist = Uuid::new_v4();
    sqlx::query("INSERT INTO artists(id,name,sort_key,created_at) VALUES (?,'Artist','artist',1)")
        .bind(artist.to_string())
        .execute(database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,duration_ms,added_at,revision) VALUES (?,'Track','track','master',120000,1,1)")
        .bind(recording.to_string()).execute(database).await.unwrap();
    sqlx::query("INSERT INTO recording_credits(recording_id,position,artist_id,role) VALUES (?,0,?,'credited')")
        .bind(recording.to_string()).bind(artist.to_string()).execute(database).await.unwrap();
    recording
}

#[tokio::test]
async fn radio_playlist_can_be_deleted_before_it_reaches_the_local_projection() {
    let service = service(true).await;
    let database = service.database.clone();
    let offline = &service.offline;
    let root = service.directory.path().join("device");
    let (first, owner) = service.client("device").await;
    let (second, _) = service.client("observer").await;
    let recording = seed_recording(&database).await;
    let ordinary = Uuid::new_v4();
    playlists::create_playlist(
        &first,
        serde_json::from_value(json!({"id":ordinary,"title":"Ordinary"})).unwrap(),
        Uuid::new_v4(),
        false,
    )
    .await
    .unwrap();
    update(&first, Uuid::new_v4()).await.unwrap();

    // This save is committed after the local cursor: GET can read it, but
    // playlist_cards has no row yet, just as when opening directly from Radio.
    let seed = json!({"kind":"radio","seed_kind":"recording","seed_id":recording});
    let station = post(&first, STREAMS, seed.clone()).await;
    let station_id = station["station_id"].as_str().unwrap();
    let revision = station["snapshot_revision"].as_i64().unwrap();
    let saved = post(
        &first,
        &format!("v1/me/recommendations/radios/{station_id}/snapshots/{revision}/playlist"),
        json!({"title":"Saved station"}),
    )
    .await;
    let playlist: Uuid = serde_json::from_value(saved["id"].clone()).unwrap();
    assert_eq!(saved["revision"], 2);
    let profile_url = api::server_url(&service.origin).unwrap();
    let path = profile_path(&root, &profile_url, owner).unwrap();
    let mut projection = open_projection(&path).await.unwrap();
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM playlist_cards WHERE entity_id=?)")
            .bind(playlist.to_string())
            .fetch_one(&mut projection)
            .await
            .unwrap();
    assert!(!exists);
    assert!(playlist_page(&first).await["items"]
        .as_array()
        .unwrap()
        .iter()
        .any(|item| item["id"] == json!(playlist)));
    let op = Uuid::new_v4();
    // Existing local-only deletion reproduces the reported error.
    {
        let current = first.lock_session().await;
        assert_eq!(
            playlists::outbox::delete(&first, current.as_ref().unwrap(), playlist, op, 2).await,
            Err(AuthError::PlaylistNotFound)
        );
    }
    assert_eq!(
        playlists::queue_deletion(&first, playlist, op, 1).await,
        Err(AuthError::SyncConflict)
    );
    for _ in 0..2 {
        playlists::queue_deletion(&first, playlist, op, 2)
            .await
            .unwrap();
    }
    let number: i64 =
        sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind='playlist_delete'")
            .fetch_one(&mut projection)
            .await
            .unwrap();
    assert_eq!(number, 1);
    let visible = |page: Value| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(visible(playlist_page(&first).await), vec![json!(ordinary)]);

    // The first push commits on the server but its response is lost. The
    // pending intent must persist across offline restart and replay.
    let sync = Uuid::new_v4();
    assert_eq!(
        update(&first, sync).await,
        Err(AuthError::ServiceUnavailable)
    );
    drop(first);
    offline.store(true, Ordering::Relaxed);
    let first = AuthClient::new(root.clone()).unwrap();
    assert_eq!(visible(playlist_page(&first).await), vec![json!(ordinary)]);
    offline.store(false, Ordering::Relaxed);
    update(&first, sync).await.unwrap();
    update(&second, Uuid::new_v4()).await.unwrap();
    assert_eq!(visible(playlist_page(&second).await), vec![json!(ordinary)]);
    let station_after = post(&first, STREAMS, seed).await;
    assert_eq!(station_after["station_id"], station_id);
    assert_ne!(station_after["items"], json!([]));
    let unaffected: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM recordings WHERE id=?)")
        .bind(recording.to_string())
        .fetch_one(&database)
        .await
        .unwrap();
    assert!(unaffected);
    let tombstones: i64 = sqlx::query_scalar("SELECT count(*) FROM change_log WHERE kind='playlist' AND operation='delete' AND entity_key=?")
        .bind(playlist.to_string()).fetch_one(&database).await.unwrap();
    assert_eq!(tombstones, 1);

    // The ordinary cached playlist still uses the same native command/outbox.
    playlists::queue_deletion(&first, ordinary, Uuid::new_v4(), 1)
        .await
        .unwrap();
    update(&first, Uuid::new_v4()).await.unwrap();
    offline.store(true, Ordering::Relaxed);
    assert!(visible(playlist_page(&first).await).is_empty());

    service.stop().await;
}

// The server allows only two concurrent frozen snapshots per account. This
// independently exercises a truly new profile without consuming the warm
// reconnect scenario's snapshot slots or changing production limits.
#[tokio::test]
async fn deletion_before_the_first_snapshot_does_not_hide_other_online_playlists() {
    let service = service(false).await;
    let (cold, account) = service.client("without-snapshot").await;
    let (observer, _) = service.client("observer").await;
    let recording = seed_recording(&service.database).await;
    let station = post(
        &cold,
        STREAMS,
        json!({"kind":"radio","seed_kind":"recording","seed_id":recording}),
    )
    .await;
    let station_id = station["station_id"].as_str().unwrap();
    let revision = station["snapshot_revision"].as_i64().unwrap();

    let kept = Uuid::new_v4();
    playlists::create_playlist(
        &observer,
        serde_json::from_value(json!({"id":kept,"title":"Keep this"})).unwrap(),
        Uuid::new_v4(),
        false,
    )
    .await
    .unwrap();
    let copy = post(
        &cold,
        &format!("v1/me/recommendations/radios/{station_id}/snapshots/{revision}/playlist"),
        json!({"title":"Saved before first snapshot"}),
    )
    .await;
    let copy_id: Uuid = serde_json::from_value(copy["id"].clone()).unwrap();
    playlists::queue_deletion(&cold, copy_id, Uuid::new_v4(), 2)
        .await
        .unwrap();
    let origin = api::server_url(&service.origin).unwrap();
    let path = profile_path(
        &service.directory.path().join("without-snapshot"),
        &origin,
        account,
    )
    .unwrap();
    let mut projection = open_projection(&path).await.unwrap();
    let has_snapshot: bool =
        sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sync_state WHERE scope='library')")
            .fetch_one(&mut projection)
            .await
            .unwrap();
    assert!(!has_snapshot);

    let visible = |page: Value| {
        page["items"]
            .as_array()
            .unwrap()
            .iter()
            .map(|x| x["id"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(visible(playlist_page(&cold).await), vec![json!(kept)]);
    let before = visible(playlist_page(&observer).await);
    assert!(before.contains(&json!(copy_id)) && before.contains(&json!(kept)));
    update(&cold, Uuid::new_v4()).await.unwrap();
    update(&observer, Uuid::new_v4()).await.unwrap();
    service.offline.store(true, Ordering::Relaxed);
    for client in [&cold, &observer] {
        let page = playlist_page(client).await;
        assert_eq!(page["cached"], true);
        assert_eq!(visible(page), vec![json!(kept)]);
    }
    service.stop().await;
}

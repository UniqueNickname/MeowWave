use sqlx::{Connection, SqliteConnection};

use super::*;

const ARTIST: &str = "AAAAAAAAAAAAAAAAAAAAA1";
const SAME_NAME_ARTIST: &str = "AAAAAAAAAAAAAAAAAAAAA2";
const ALBUM: &str = "BBBBBBBBBBBBBBBBBBBBB1";
const OTHER_EDITION: &str = "BBBBBBBBBBBBBBBBBBBBB2";
const TRACK: &str = "CCCCCCCCCCCCCCCCCCCCC1";

async fn fixture() -> SqliteConnection {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    insert_fixtures(&mut db).await;
    db
}

async fn insert_fixtures(db: &mut SqliteConnection) {
    sqlx::raw_sql(include_str!(
        "../../../../../../scripts/catalog_import/schema.sql"
    ))
    .execute(&mut *db)
    .await
    .unwrap();
    sqlx::raw_sql(
        "INSERT INTO artist(id, external_id, title) VALUES
            (1,'AAAAAAAAAAAAAAAAAAAAA1','Same name'), (2,'AAAAAAAAAAAAAAAAAAAAA2','Same name');
         INSERT INTO album(id, external_id, title, release_year) VALUES
            (1,'BBBBBBBBBBBBBBBBBBBBB1','Edition',2020), (2,'BBBBBBBBBBBBBBBBBBBBB2','Edition',NULL);
         INSERT INTO track(id, external_id, title, search_title, artist_id, album_id, artist_display, album_display, unknown) VALUES
            (1,'CCCCCCCCCCCCCCCCCCCCC1','Track B','track b',1,1,'Same name','Edition',0),
            (2,'CCCCCCCCCCCCCCCCCCCCC2','Track A','track a',1,1,'Same name','Edition',0),
            (3,'CCCCCCCCCCCCCCCCCCCCC3','Bonus','bonus',2,2,'Same name','Edition',0);
         CREATE INDEX track_artist ON track(artist_id,id);
         CREATE INDEX track_album ON track(album_id,id);",
    ).execute(&mut *db).await.unwrap();
}

#[tokio::test]
async fn partial_release_keeps_the_year_only_and_pages_stably_with_no_invented_positions() {
    let mut db = fixture().await;
    let (entity, first) = read_page(&mut db, EntityKind::Release, ALBUM, None, 1)
        .await
        .unwrap();
    let repr = serde_json::to_value(entity).unwrap();
    assert_eq!(repr["year"], 2020);
    assert!(repr.get("date").is_none());
    assert!(
        repr["artist"].is_null(),
        "primary artist is not album artist"
    );
    assert_eq!(first.len(), 2, "one lookahead row");
    assert_eq!(first[0].external_id, TRACK);
    let (_, next) = read_page(&mut db, EntityKind::Release, ALBUM, Some(first[0].id), 1)
        .await
        .unwrap();
    assert_eq!(next.len(), 1);
    let last = serde_json::to_value(next.into_iter().next().unwrap().hit().unwrap()).unwrap();
    assert_eq!(last["title"], "Track A");
    assert!(last.get("position").is_none());
    assert!(last.get("disc").is_none());
    let (other, rows) = read_page(&mut db, EntityKind::Release, OTHER_EDITION, None, 10)
        .await
        .unwrap();
    assert_eq!(other.title, "Edition");
    assert!(other.year.is_none());
    assert_eq!(
        rows.iter().map(|t| t.title.as_str()).collect::<Vec<_>>(),
        ["Bonus"]
    );
    let plan: Vec<(i64, i64, i64, String)> = sqlx::query_as(
        "EXPLAIN QUERY PLAN SELECT id FROM track WHERE album_id=? AND id>? ORDER BY id LIMIT 10",
    )
    .bind(1)
    .bind(0)
    .fetch_all(&mut db)
    .await
    .unwrap();
    assert!(plan
        .iter()
        .any(|(_, _, _, detail)| detail.contains("track_album")));
}

#[tokio::test]
async fn typed_links_keep_same_names_separate_and_only_include_primary_artist_memberships() {
    let mut db = fixture().await;
    let (_, one) = read_page(&mut db, EntityKind::Artist, ARTIST, None, 10)
        .await
        .unwrap();
    let (_, two) = read_page(&mut db, EntityKind::Artist, SAME_NAME_ARTIST, None, 10)
        .await
        .unwrap();
    assert_eq!(one.len(), 2);
    assert_eq!(two[0].title, "Bonus");
    let (track, rows) = read_page(&mut db, EntityKind::Recording, TRACK, None, 10)
        .await
        .unwrap();
    assert_eq!(rows.len(), 1);
    assert_eq!(track.artist_ref.as_deref(), Some(ARTIST));
    assert_eq!(track.album_ref.as_deref(), Some(ALBUM));
    assert!(matches!(
        read_page(&mut db, EntityKind::Release, ARTIST, None, 10).await,
        Err(AuthFailure::ReleaseNotFound)
    ));
}

#[tokio::test]
async fn authenticated_http_entity_page_has_no_write_and_rejects_cross_entity_cursor() {
    use axum::{
        body::{to_bytes, Body},
        http::{Request, StatusCode},
        routing::get,
        Router,
    };
    use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
    use sqlx::sqlite::SqliteConnectOptions;
    use tower::ServiceExt;

    let root = tempfile::tempdir().unwrap();
    let id = "a".repeat(64);
    let mut seed = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(root.path().join(format!("catalog-{id}.sqlite")))
            .create_if_missing(true),
    )
    .await
    .unwrap();
    insert_fixtures(&mut seed).await;
    sqlx::query("INSERT INTO manifest VALUES(1,?)")
        .bind(serde_json::json!({"snapshot_id":id,"format_version":1,"state":"ready"}).to_string())
        .execute(&mut seed)
        .await
        .unwrap();
    seed.close().await.unwrap();
    std::fs::write(
        root.path().join("current.json"),
        serde_json::json!({"snapshot_id":id}).to_string(),
    )
    .unwrap();

    let database = crate::open_database(&root.path().join("server.sqlite"))
        .await
        .unwrap();
    crate::auth::bootstrap_admin(&database, "Listener", "synthetic fixture password")
        .await
        .unwrap();
    let auth_api = crate::auth::auth_router(database.clone(), &root.path().join("test-key"))
        .await
        .unwrap();
    let source: SocketAddr = "127.0.0.1:1234".parse().unwrap();
    let login = auth_api.oneshot(Request::post("/v1/auth/login")
        .extension(ConnectInfo(source)).header(header::CONTENT_TYPE, "application/json")
        .body(Body::from(serde_json::json!({"username":"Listener","password":"synthetic fixture password",
                "device":{"id":Uuid::new_v4(),"name":"Fixture","platform":"windows"}}).to_string())).unwrap())
        .await.unwrap();
    assert_eq!(login.status(), StatusCode::OK);
    let login: serde_json::Value =
        serde_json::from_slice(&to_bytes(login.into_body(), 8192).await.unwrap()).unwrap();
    let token = login["access_token"].as_str().unwrap();
    let (routes, mut catalog) =
        crate::catalog::router(database.clone(), XChaCha20Poly1305::new(&[1; 32].into()));
    drop(routes);
    Arc::get_mut(&mut catalog).unwrap().local_identity =
        crate::catalog::local_identity::Runtime::for_snapshot_test(root.path().to_owned());
    let app = Router::new()
        .route("/v1/catalog/local/{kind}/{id}", get(read))
        .with_state(catalog);
    let get = |path: String, auth: bool| {
        let request = Request::get(path).extension(ConnectInfo(source));
        let request = if auth {
            request.header(header::AUTHORIZATION, format!("Bearer {token}"))
        } else {
            request
        };
        app.clone().oneshot(request.body(Body::empty()).unwrap())
    };
    let base = format!("/v1/catalog/local/release/{ALBUM}?limit=1");
    assert_eq!(
        get(base.clone(), false).await.unwrap().status(),
        StatusCode::UNAUTHORIZED
    );
    let response = get(base.clone(), true).await.unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(response.headers()[header::CACHE_CONTROL], "no-store");
    let response: serde_json::Value =
        serde_json::from_slice(&to_bytes(response.into_body(), 8192).await.unwrap()).unwrap();
    assert_eq!(response["catalog_entity"]["year"], 2020);
    assert_eq!(response["items"][0]["entry"]["external_id"], TRACK);
    assert!(response["items"][0]["entry"].get("position").is_none());
    let cursor = response["next_cursor"].as_str().unwrap();
    assert_eq!(
        get(format!("{base}&cursor={cursor}"), true)
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    assert_eq!(
        get(
            format!("/v1/catalog/local/release/{OTHER_EDITION}?cursor={cursor}"),
            true
        )
        .await
        .unwrap()
        .status(),
        StatusCode::GONE
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM recordings")
            .fetch_one(&database)
            .await
            .unwrap(),
        0
    );
}

#[path = "support/desktop_fixture.rs"]
mod desktop_fixture;

use std::net::SocketAddr;

use axum::{
    body::{to_bytes, Body},
    extract::ConnectInfo,
    http::{header, Request, StatusCode},
    Router,
};
use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};
use serde_json::{json, Value};
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const BASE: &str = "/v1/admin/catalog-mutations";
const PASSWORD: &str = "synthetic integration passphrase";

async fn call(
    app: &Router,
    method: &str,
    url: &str,
    token: Option<&str>,
    body: Option<Value>,
    key: Option<Uuid>,
) -> (StatusCode, Value) {
    let mut request = Request::builder()
        .method(method)
        .uri(url)
        .extension(ConnectInfo("127.0.0.1:1234".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        request = request.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    if let Some(key) = key {
        request = request.header("idempotency-key", key.to_string());
    }
    let request = match body {
        Some(body) => request
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string())),
        None => request.body(Body::empty()),
    }
    .unwrap();
    let response = app.clone().oneshot(request).await.unwrap();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), 1024 * 1024).await.unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

async fn login(app: &Router, account: &str) -> String {
    let (status, session) = call(
        app,
        "POST",
        "/v1/auth/login",
        None,
        Some(json!({
            "username":account,"password":PASSWORD,
            "device":{"id":Uuid::new_v4(),"name":"Contract fixture","platform":"windows"},
        })),
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{session}");
    session["access_token"].as_str().unwrap().to_owned()
}

async fn setup(path: &std::path::Path) -> (SqlitePool, Router, String) {
    let db = open_database(&path.join("server.sqlite")).await.unwrap();
    bootstrap_admin(&db, "Owner", PASSWORD).await.unwrap();
    let app = auth_router(db.clone(), &path.join("key")).await.unwrap();
    let app = desktop_fixture::with_operator(app, db.clone());
    let token = login(&app, "Owner").await;
    (db, app, token)
}

async fn commit(app: &Router, token: &str, command: Value) -> (StatusCode, Value) {
    call(
        app,
        "POST",
        BASE,
        Some(token),
        Some(command),
        Some(Uuid::new_v4()),
    )
    .await
}

async fn create(app: &Router, token: &str, entity: Value) -> Value {
    let (status, view) = commit(app, token, json!({"operation":"create","entity":entity})).await;
    assert_eq!(status, StatusCode::CREATED, "{view}");
    view
}

fn artist(name: &str) -> Value {
    json!({"kind":"artist","name":name,"aliases":[]})
}

#[tokio::test]
async fn exact_id_manual_catalog_contract_and_rollback() {
    let folder = tempfile::tempdir().unwrap();
    let (db, app, admin) = setup(folder.path()).await;
    let account = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO users SELECT ?, 'Listener', 'listener',password_hash,'user',
        'active',1,created_at,updated_at FROM users WHERE role='admin'",
    )
    .bind(account)
    .execute(&db)
    .await
    .unwrap();
    let member = login(&app, "Listener").await;
    let preview = call(
        &app,
        "POST",
        &format!("{BASE}/artist-preview"),
        Some(&member),
        Some(json!({"name":"Identical Artist"})),
        None,
    )
    .await;
    assert_eq!(preview.0, StatusCode::FORBIDDEN);
    let command = json!({"operation":"create","entity":artist("Identical Artist")});
    let (denied, _) = commit(&app, &member, command.clone()).await;
    assert_eq!(denied, StatusCode::FORBIDDEN);
    let key = Uuid::new_v4();
    let (status, first) = call(
        &app,
        "POST",
        BASE,
        Some(&admin),
        Some(command.clone()),
        Some(key),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let (replay_status, replayed) =
        call(&app, "POST", BASE, Some(&admin), Some(command), Some(key)).await;
    assert_eq!((replay_status, replayed), (status, first.clone()));
    let (conflict, _) = call(
        &app,
        "POST",
        BASE,
        Some(&admin),
        Some(json!({"operation":"create","entity":artist("Other")})),
        Some(key),
    )
    .await;
    assert_eq!(conflict, StatusCode::CONFLICT);
    let second = create(&app, &admin, artist("Identical Artist")).await;
    assert_ne!(first["id"], second["id"]);
    let first_id = first["id"].as_str().unwrap();
    let forbidden = call(
        &app,
        "GET",
        &format!("{BASE}/artist/{first_id}"),
        Some(&member),
        None,
        None,
    )
    .await;
    assert_eq!(forbidden.0, StatusCode::FORBIDDEN);

    let recording=create(&app,&admin,json!({"kind":"recording","title":"Sonata", "duration_ms":180000,
       "version_kind":"original","explicit":false,"credits":[{"artist_id":first_id,"role":"credited"}]})).await;
    let group=create(&app,&admin,json!({"kind":"release_group","title":"Concert","release_type":"album","first_date":"2024-02"})).await;
    let release=create(&app,&admin,json!({"kind":"release","group_id":group["id"],"title":"Edition",
        "release_date":"2024-02-29","credits":[{"artist_id":first_id,"credited_name":"Identical Artist","joinphrase":""}],
        "tracks":[{"disc":2,"position":1,"recording_id":recording["id"]}]})).await;
    assert_eq!(release["entity"]["tracks"][0]["disc"], 2);
    assert_eq!(release["entity"]["release_date"], "2024-02-29");
    assert_eq!(group["entity"]["first_date"], "2024-02");
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM catalog_external_ids")
        .fetch_one(&db)
        .await
        .unwrap();
    assert_eq!(count, 0);

    let rr = format!("{BASE}/recording/{}", recording["id"].as_str().unwrap());
    let (status, before) = call(&app, "GET", &rr, Some(&admin), None, None).await;
    assert_eq!(status, StatusCode::OK);
    // Publishing the release placement already advanced the recording revision.
    assert_ne!(before["revision"], recording["revision"]);
    let bad = json!({"operation":"update","id":before["id"],"expected_revision":before["revision"],
       "entity":{"kind":"recording","title":"Must not persist", "version_kind":"original",
         "credits":[{"artist_id":Uuid::new_v4(),"role":"credited"}]}});
    assert_eq!(commit(&app, &admin, bad).await.0, StatusCode::CONFLICT);
    assert_eq!(
        call(&app, "GET", &rr, Some(&admin), None, None).await.1,
        before
    );
    let valid = json!({"operation":"update","id":recording["id"],"expected_revision":before["revision"],
       "entity":{"kind":"recording","title":"New sonata","version_kind":"original"}});
    let (ok, updated) = commit(&app, &admin, valid.clone()).await;
    assert_eq!(ok, StatusCode::OK, "{updated}");
    assert_eq!(updated["id"], recording["id"]);
    assert_eq!(updated["entity"]["credits"][0]["artist_id"], first_id);
    assert_eq!(commit(&app, &admin, valid).await.0, StatusCode::CONFLICT);
    let locks: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recording_metadata_locks WHERE recording_id=?")
            .bind(recording["id"].as_str().unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(locks, 4);
    let audit:i64=sqlx::query_scalar("SELECT count(*) FROM audit_log WHERE action IN ('create_catalog_entity','update_catalog_entity')")
        .fetch_one(&db).await.unwrap();
    assert_eq!(audit, 6);
}

#[tokio::test]
async fn archive_requires_fresh_validated_device_plan_and_preserves_references() {
    let folder = tempfile::tempdir().unwrap();
    let (db, app, admin) = setup(folder.path()).await;
    let artist = create(&app, &admin, artist("Archivable")).await;
    let id = artist["id"].as_str().unwrap();
    let recording = create(
        &app,
        &admin,
        json!({"kind":"recording","title":"Referenced", "version_kind":"original",
         "credits":[{"artist_id":id,"role":"credited"}]}),
    )
    .await;
    let target = json!({"kind":"artist","id":id,"expected_revision":artist["revision"]});
    let (_, plan) = call(
        &app,
        "POST",
        &format!("{BASE}/archive-preview"),
        Some(&admin),
        Some(target),
        None,
    )
    .await;
    let plan_id = plan["plan_id"].as_str().unwrap();
    let archive = json!({"operation":"deactivate","plan_id":plan_id});
    assert_eq!(
        commit(&app, &admin, archive.clone()).await.0,
        StatusCode::CONFLICT
    );
    let other = login(&app, "Owner").await;
    let url = format!("{BASE}/archive-plans/{plan_id}/validate");
    assert_eq!(
        call(&app, "POST", &url, Some(&other), None, None).await.0,
        StatusCode::CONFLICT
    );
    let (status, verified) = call(&app, "POST", &url, Some(&admin), None, None).await;
    assert_eq!(status, StatusCode::OK, "{verified}");
    assert_eq!(verified["validated"], true);
    let (status, archived) = commit(&app, &admin, archive).await;
    assert_eq!(status, StatusCode::OK, "{archived}");
    assert_eq!(archived["archived"], true);
    let referenced: String =
        sqlx::query_scalar("SELECT artist_id FROM recording_credits WHERE recording_id=?")
            .bind(recording["id"].as_str().unwrap())
            .fetch_one(&db)
            .await
            .unwrap();
    assert_eq!(referenced, id);
    let (ok, results) = call(
        &app,
        "GET",
        "/v1/catalog/search?q=Archivable&kind=artist",
        Some(&admin),
        None,
        None,
    )
    .await;
    assert_eq!(ok, StatusCode::OK, "{results}");
    assert_eq!(results["items"], json!([]));
    assert_eq!(
        call(
            &app,
            "GET",
            &format!("{BASE}/artist/{id}"),
            Some(&admin),
            None,
            None
        )
        .await
        .1,
        archived
    );
    let denied = json!({"operation":"create","entity":{"kind":"recording","title":"New link","version_kind":"original",
        "credits":[{"artist_id":id,"role":"credited"}]}});
    assert_eq!(commit(&app, &admin, denied).await.0, StatusCode::CONFLICT);
}

#[tokio::test]
async fn upgrade_keeps_existing_likes_playlists_and_canonical_ids() {
    use meowwave_server::sqlite_options;
    use sqlx::{migrate::Migrator, Connection, SqliteConnection};
    use std::borrow::Cow;

    let temp = tempfile::tempdir().unwrap();
    let mut conn =
        SqliteConnection::connect_with(&sqlite_options(&temp.path().join("before.sqlite")))
            .await
            .unwrap();
    let full = sqlx::migrate!();
    let previous = Migrator {
        migrations: Cow::Owned(full.iter().filter(|m| m.version < 131).cloned().collect()),
        ..Migrator::DEFAULT
    };
    previous.run(&mut conn).await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO users VALUES('u','Legacy','legacy','not a password hash','user','active',1,0,0);
         INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
             VALUES('r','Legacy','legacy','original',0,3);
         INSERT INTO likes VALUES('u','r',1,1,0);
         INSERT INTO playlists(id,user_id,title,description,revision,deleted_at) VALUES('p','u','Legacy list',NULL,2,NULL);
         INSERT INTO playlist_items(id,user_id,playlist_id,recording_id,order_key,deleted_at)
           VALUES('item','u','p','r',1,NULL);
         INSERT INTO devices(id,user_id,name,platform,last_seen) VALUES('device','u','Fixture','windows',0);
         INSERT INTO admin_action_receipts VALUES('u','device','old','recording_metadata','r',zeroblob(32),NULL,200,1);",
    ).execute(&mut conn).await.unwrap();
    full.run(&mut conn).await.unwrap();
    let actual: (String, String, i64) = sqlx::query_as(
        "SELECT r.id,r.title,r.revision FROM recordings r
         JOIN likes l ON l.entity_id=r.id AND l.active=1
         JOIN playlist_items p ON p.recording_id=r.id AND p.deleted_at IS NULL WHERE p.id='item'",
    )
    .fetch_one(&mut conn)
    .await
    .unwrap();
    assert_eq!(actual, ("r".into(), "Legacy".into(), 3));
    let states: i64 = sqlx::query_scalar("SELECT count(*) FROM admin_catalog_entities")
        .fetch_one(&mut conn)
        .await
        .unwrap();
    assert_eq!(states, 0);
    let receipt: String =
        sqlx::query_scalar("SELECT action FROM admin_action_receipts WHERE request_id='old'")
            .fetch_one(&mut conn)
            .await
            .unwrap();
    assert_eq!(receipt, "recording_metadata");
}

#[tokio::test]
async fn artist_editor_keeps_original_name_and_external_identity_separate() {
    let temp = tempfile::tempdir().unwrap();
    let (db, app, admin) = setup(temp.path()).await;
    let first=create(&app,&admin,json!({"kind":"artist","name":"Twin Artists","display_name":"Stage Alias",
        "biography":"Line one\nLine two", "language":"en-US","aliases":["Alternate Alias"],"country":"US"})).await;
    let second = create(&app, &admin, artist("Twin Artists")).await;
    let id = first["id"].as_str().unwrap();
    let mbid = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO catalog_external_ids(provider,entity_kind,external_id,artist_id)
        VALUES('musicbrainz','artist',?,?)",
    )
    .bind(&mbid)
    .bind(id)
    .execute(&db)
    .await
    .unwrap();
    let read_url = format!("{BASE}/artist/{id}");
    let (ok, editor) = call(&app, "GET", &read_url, Some(&admin), None, None).await;
    assert_eq!(ok, StatusCode::OK, "{editor}");
    assert_eq!(editor["entity"]["name"], "Twin Artists");
    assert_eq!(editor["entity"]["display_name"], "Stage Alias");
    assert_eq!(
        editor["external_ids"],
        json!([{"provider":"musicbrainz","external_id":mbid}])
    );
    let (ok, public) = call(
        &app,
        "GET",
        &format!("/v1/catalog/artists/{id}"),
        Some(&admin),
        None,
        None,
    )
    .await;
    assert_eq!(ok, StatusCode::OK, "{public}");
    assert_eq!(public["name"], "Stage Alias");
    assert_eq!(public["biography"], "Line one\nLine two");
    assert_eq!(public["language"], "en-US");
    let (ok, results) = call(
        &app,
        "GET",
        "/v1/catalog/search?q=Stage%20Alias&kind=artist",
        Some(&admin),
        None,
        None,
    )
    .await;
    assert_eq!(ok, StatusCode::OK, "{results}");
    assert_eq!(results["items"][0]["artist"]["id"], id);
    let (ok, preview) = call(
        &app,
        "POST",
        &format!("{BASE}/artist-preview"),
        Some(&admin),
        Some(json!({"name":"Twin Artists","except":id})),
        None,
    )
    .await;
    assert_eq!(ok, StatusCode::OK, "{preview}");
    assert_eq!(preview["items"].as_array().unwrap().len(), 1);
    assert_eq!(preview["items"][0]["id"], second["id"]);
    assert_eq!(preview["items"][0]["external_ids"], json!([]));
    let (new,r)=commit(&app,&admin,json!({"operation":"update","id":id,"expected_revision":editor["revision"],
        "entity":{"kind":"artist","name":"Twin Artists","display_name":"New Alias","language":"ru","biography":"Updated"}})).await;
    assert_eq!(new, StatusCode::OK, "{r}");
    assert_ne!(r["revision"], editor["revision"]);
    assert_eq!(r["external_ids"], editor["external_ids"]);
}

#[path = "admin_catalog_mutations/album.rs"]
mod album;

#[path = "admin_catalog_mutations/recording.rs"]
mod recording;

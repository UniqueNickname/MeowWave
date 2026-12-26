use super::*;
use axum::{
    body::{to_bytes, Body},
    http::{header, Request},
    Router,
};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use serde_json::Value;
use sqlx::SqlitePool;
use tower::ServiceExt;
use uuid::Uuid;

const NOW: i64 = 1_000_000;

fn recording(index: u32) -> String {
    format!("00000000-0000-4000-8000-{index:012}")
}

async fn seed(db: &SqlitePool) {
    sqlx::raw_sql(
        "INSERT INTO users VALUES
             ('one','one','one','fixture','admin','active',1,1,1),
             ('two','two','two','fixture','user','active',1,1,1);
         INSERT INTO devices(id,user_id,name,platform,last_seen,revoked_at) VALUES
             ('android-one','one','phone','android',1,NULL),
             ('windows-one','one','desktop','windows',1,NULL),
             ('revoked-one','one','old desktop','windows',1,1),
             ('android-two','two','another phone','android',1,NULL);
         INSERT INTO artists(id,name,sort_key,created_at) VALUES ('artist','Fixture artist','fixture',1);
         INSERT INTO playlists(id,user_id,title,revision) VALUES ('own-playlist','one','Own',1);
         INSERT INTO release_groups(id,title,sort_key,type,date_precision,created_at)
             VALUES ('group','Own Album','own album','album','unknown',1);
         INSERT INTO releases(id,group_id,title,date_precision,revision)
             VALUES ('release','group','Own Album','unknown',1);
         INSERT INTO saved_albums VALUES ('one','group',1,1,1);
         INSERT INTO embedding_models(id,name,version,dim,manifest,artifact_digest,status,license,created_at,updated_at)
             VALUES ('model','Current','1',2,'{\"runtime\":\"onnxruntime\"}',lower(hex(zeroblob(32))),'allowed','test',1,2),
                    ('old','Obsolete','1',2,'{\"runtime\":\"onnxruntime\"}',lower(hex(zeroblob(32))),'allowed','test',1,1);",
    )
    .execute(db)
    .await
    .unwrap();
    for index in 1..=16 {
        let id = recording(index);
        sqlx::query("INSERT INTO recordings(id,title,sort_key,duration_ms,version_kind,added_at,revision) VALUES(?,?,?,3000,'original',1,1)")
            .bind(&id).bind(format!("Synthetic {index}")).bind(&id)
            .execute(db).await.unwrap();
        sqlx::query("INSERT INTO recording_credits VALUES(?1,0,'artist','credited')")
            .bind(&id)
            .execute(db)
            .await
            .unwrap();
    }
    for (user, index, active, changed_at) in [
        ("one", 1, 1, 1),
        ("one", 9, 1, 1),
        ("one", 8, 0, 3),
        ("one", 14, 1, 1),
        ("one", 11, 1, 1),
        ("one", 12, 1, 1),
        ("two", 7, 1, 1),
    ] {
        sqlx::query("INSERT INTO likes VALUES(?,?,?,1,?)")
            .bind(user)
            .bind(recording(index))
            .bind(active)
            .bind(changed_at)
            .execute(db)
            .await
            .unwrap();
    }
    for (alias, canonical) in [(9, 1), (14, 8)] {
        sqlx::query("UPDATE recordings SET merged_to=? WHERE id=?")
            .bind(recording(canonical))
            .bind(recording(alias))
            .execute(db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO playlist_items(id,user_id,playlist_id,recording_id,order_key) VALUES('item','one','own-playlist',?,1)")
        .bind(recording(2)).execute(db).await.unwrap();
    sqlx::query("INSERT INTO release_tracks VALUES('release',1,1,?)")
        .bind(recording(3))
        .execute(db)
        .await
        .unwrap();
    for (user, device, index) in [
        ("one", "windows-one", 4),
        ("one", "windows-one", 10),
        ("one", "revoked-one", 13),
        ("two", "android-two", 7),
    ] {
        sqlx::query("INSERT INTO device_availability VALUES(?,?,?,'available',1,1)")
            .bind(user)
            .bind(device)
            .bind(recording(index))
            .execute(db)
            .await
            .unwrap();
    }
    sqlx::query(
        "INSERT INTO storage_download_operations VALUES('one','android-one','operation',?)",
    )
    .bind(recording(5))
    .execute(db)
    .await
    .unwrap();
    sqlx::query("INSERT INTO storage_local_import_uploads VALUES('one','windows-one',?,lower(hex(zeroblob(32))))")
        .bind(recording(6)).execute(db).await.unwrap();
    for (index, status, lease) in [
        (2, "running", Some(i64::MAX)),
        (3, "retry", None),
        (4, "queued", None),
        (6, "failed", None),
        (7, "running", Some(i64::MAX)),
        (10, "running", Some(1)),
        (12, "succeeded", None),
    ] {
        sqlx::query("INSERT INTO jobs(id,kind,scope,slot,status,scheduled_at,next_attempt_at,lease_until) VALUES(?,'embedding_analysis',?,?,?,1,1,?)")
            .bind(format!("job-{index}")).bind(recording(index)).bind(slot("model","1")).bind(status).bind(lease)
            .execute(db).await.unwrap();
    }
    for (index, model, dim) in [(1, "model", 2), (11, "old", 2), (12, "model", 1)] {
        sqlx::query("INSERT INTO embeddings(recording_id,model_id,version,dim,vector,checksum,provenance,created_at) VALUES(?,?,'1',?,zeroblob(?*4),lower(hex(zeroblob(32))),'synthetic',1)")
            .bind(recording(index)).bind(model).bind(dim).bind(dim).execute(db).await.unwrap();
    }
}

async fn seed_lyrics(db: &SqlitePool) {
    for (node, heartbeat) in [("online", NOW), ("offline", 1)] {
        sqlx::query("INSERT INTO storage_nodes(id,credential_hash,endpoint,generation,last_heartbeat) VALUES(?,?,?,?,?)")
            .bind(node).bind(vec![if node == "online" { 1_u8 } else { 2_u8 }; 32])
            .bind("http://127.0.0.1:1234").bind(1).bind(heartbeat)
            .execute(db).await.unwrap();
    }
    for index in [1, 2, 3, 4, 5, 6, 7, 10, 11] {
        let asset = format!("asset-{index}");
        let digest = format!("{index:064x}");
        let node = if index == 10 { "offline" } else { "online" };
        sqlx::query("INSERT INTO audio_assets(id,recording_id,sha256,size_bytes,container,codec,duration_ms,verification_state) VALUES(?,?,?,1024,'flac','flac',3000,'verified')")
            .bind(&asset).bind(recording(index)).bind(&digest).execute(db).await.unwrap();
        sqlx::query("INSERT INTO storage_objects(node_id,object_key,size_bytes,generation,status,verified_at) VALUES(?,?,1024,1,'ready',1)")
            .bind(node).bind(&digest).execute(db).await.unwrap();
        sqlx::query("INSERT INTO storage_audio_objects VALUES(?,?,?)")
            .bind(&asset)
            .bind(node)
            .bind(&digest)
            .execute(db)
            .await
            .unwrap();
        if index != 11 {
            sqlx::query("INSERT INTO storage_asset_permissions VALUES(?,'audio','test',1)")
                .bind(&asset)
                .execute(db)
                .await
                .unwrap();
        }
        let status = match index {
            1 | 5 | 7 | 10 => "ready",
            2 => "missing",
            3 => "retry",
            _ => continue,
        };
        sqlx::query("INSERT INTO storage_lyrics(node_id,asset_id,generation,query,status,digest,size_bytes,format,next_attempt_at)
            SELECT node_id,asset_id,CASE WHEN recording_id=?3 THEN 2 ELSE 1 END,query,?2,
              CASE WHEN ?2='ready' THEN lower(hex(zeroblob(32))) END,
              CASE WHEN ?2='ready' THEN 128 END,
              CASE WHEN ?2='ready' THEN 'lrc' END,?4
            FROM storage_lyrics_candidates WHERE asset_id=?1")
            .bind(&asset).bind(status).bind(recording(5)).bind(NOW+1_000)
            .execute(db).await.unwrap();
    }
    sqlx::query("INSERT INTO storage_deletions VALUES('delete','online',?,1,NULL)")
        .bind(format!("{:064x}", 6))
        .execute(db)
        .await
        .unwrap();
}

fn phases(summary: &Summary) -> Vec<(String, String)> {
    let mut items: Vec<_> = summary
        .items
        .iter()
        .map(|r| (r.recording_id.clone(), r.phase.clone()))
        .collect();
    items.sort();
    items
}

#[tokio::test]
async fn projection_uses_owner_scope_real_status_and_current_generation() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("media.sqlite"))
        .await
        .unwrap();
    seed(&db).await;
    seed_lyrics(&db).await;
    let mut connection = db.acquire().await.unwrap();

    let embeddings = project(&mut connection, "one", Kind::Embeddings, NOW, true)
        .await
        .unwrap();
    assert_eq!(
        phases(&embeddings),
        [
            (1, "ready"),
            (2, "running"),
            (3, "retry"),
            (4, "queued"),
            (5, "not_queued"),
            (6, "failed"),
            (10, "queued"),
            (11, "not_queued"),
            (12, "not_queued")
        ]
        .map(|(index, status)| (recording(index), status.to_owned()))
    );
    assert_eq!(
        (
            embeddings.total,
            embeddings.complete,
            embeddings.active,
            embeddings.pending,
            embeddings.failed,
            embeddings.missing,
            embeddings.not_queued
        ),
        (9, 1, 1, 2, 2, 0, 3)
    );

    let lyrics = project(&mut connection, "one", Kind::Lyrics, NOW, true)
        .await
        .unwrap();
    assert_eq!(
        phases(&lyrics),
        [
            (1, "ready"),
            (2, "missing"),
            (3, "retry"),
            (4, "pending"),
            (5, "pending"),
            (6, "not_queued"),
            (10, "not_queued"),
            (11, "not_queued"),
            (12, "not_queued")
        ]
        .map(|(index, status)| (recording(index), status.to_owned()))
    );
    assert_eq!(
        (
            lyrics.total,
            lyrics.complete,
            lyrics.active,
            lyrics.pending,
            lyrics.failed,
            lyrics.missing,
            lyrics.not_queued
        ),
        (9, 1, 0, 2, 1, 1, 4)
    );
    let other = project(&mut connection, "two", Kind::Lyrics, NOW, true)
        .await
        .unwrap();
    assert_eq!(phases(&other), [(recording(7), "ready".to_owned())]);
    assert!(
        !project(&mut connection, "one", Kind::Lyrics, NOW, false)
            .await
            .unwrap()
            .enabled
    );
    sqlx::query("UPDATE embedding_models SET status='disabled'")
        .execute(&mut *connection)
        .await
        .unwrap();
    assert!(
        !project(&mut connection, "one", Kind::Embeddings, NOW, true)
            .await
            .unwrap()
            .enabled
    );
}

async fn session(db: &SqlitePool, user: &str, device: &str) -> String {
    let access = crate::auth::fresh_token().unwrap();
    let refresh = crate::auth::fresh_token().unwrap();
    sqlx::query("INSERT INTO sessions(id,user_id,device_id,access_hash,refresh_hash,expires_at,access_expires_at)
        VALUES(?,?,?,?,?,?,?)")
        .bind(Uuid::new_v4().to_string()).bind(user).bind(device)
        .bind(crate::auth::token_hash(&access)).bind(crate::auth::token_hash(&refresh))
        .bind(i64::MAX).bind(i64::MAX)
        .execute(db).await.unwrap();
    access.to_string()
}

async fn get(app: &Router, path: &str, token: Option<&str>) -> (StatusCode, Value) {
    let mut builder =
        Request::get(path).extension(ConnectInfo("127.0.0.1:4321".parse::<SocketAddr>().unwrap()));
    if let Some(token) = token {
        builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
    }
    let response = app
        .clone()
        .oneshot(builder.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = response.status();
    assert_eq!(
        response
            .headers()
            .get(header::CACHE_CONTROL)
            .map(|h| h.to_str().unwrap()),
        Some("no-store")
    );
    let bytes = to_bytes(response.into_body(), 2 * 1024 * 1024)
        .await
        .unwrap();
    (status, serde_json::from_slice(&bytes).unwrap())
}

#[tokio::test]
async fn android_get_is_private_authenticated_bounded_and_read_only() {
    let directory = tempfile::tempdir().unwrap();
    let db = crate::open_database(&directory.path().join("media.sqlite"))
        .await
        .unwrap();
    seed(&db).await;
    for index in 100..150 {
        let id = recording(index);
        sqlx::query("INSERT INTO recordings(id,title,sort_key,version_kind,added_at,revision) VALUES(?,?,?,'original',1,1)")
            .bind(&id).bind("a".repeat(300)).bind(&id).execute(&db).await.unwrap();
        sqlx::query("INSERT INTO likes VALUES('one',?,1,1,1)")
            .bind(&id)
            .execute(&db)
            .await
            .unwrap();
    }
    let one = session(&db, "one", "android-one").await;
    let two = session(&db, "two", "android-two").await;
    let (app, _) = super::super::router(
        db.clone(),
        XChaCha20Poly1305::new_from_slice(&[42; 32]).unwrap(),
    );
    let path = "/v1/me/media-work/embeddings";
    assert_eq!(get(&app, path, None).await.0, StatusCode::UNAUTHORIZED);

    let (status, own) = get(&app, path, Some(&one)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(own["total"], 59);
    assert_eq!(own["items"].as_array().unwrap().len(), 40);
    for item in own["items"].as_array().unwrap() {
        assert_eq!(item.as_object().unwrap().len(), 6);
        assert!(item["title"].as_str().unwrap().chars().count() <= 160);
        assert_ne!(item["recording_id"], recording(7));
    }
    let (status, other) = get(&app, path, Some(&two)).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(other["total"], 1);
    assert_eq!(other["items"][0]["recording_id"], recording(7));
    assert_eq!(other["items"][0]["phase"], "running");
    assert_eq!(
        get(&app, "/v1/me/media-work/unknown", Some(&one)).await.0,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM jobs")
            .fetch_one(&db)
            .await
            .unwrap(),
        7
    );
    sqlx::query("UPDATE users SET status='must_change_password' WHERE id='one'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(get(&app, path, Some(&one)).await.0, StatusCode::FORBIDDEN);
    sqlx::query("UPDATE devices SET revoked_at=1 WHERE id='android-two'")
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        get(&app, path, Some(&two)).await.0,
        StatusCode::UNAUTHORIZED
    );
}

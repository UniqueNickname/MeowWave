use serde_json::{json, Value};

use super::{cache, cache_key, decisions, mask, Settings, CACHE_TTL_MS};

#[test]
fn the_api_key_only_shows_its_last_characters() {
    assert_eq!(mask(None), None);
    assert_eq!(mask(Some("")), Some("••••".to_owned()));
    assert_eq!(mask(Some("sk-1234abcd")), Some("••••abcd".to_owned()));
    assert_eq!(mask(Some("abc")), Some("••••".to_owned()));
}

#[test]
fn the_cache_key_follows_model_task_and_canonical_request() {
    let mut settings = Settings {
        version: 1,
        enabled: true,
        base_url: None,
        model: Some("m".into()),
        api_key: None,
    };
    let first = cache_key(&settings, "task", "system", &json!({ "a": 1, "b": 2 }));
    let same = cache_key(&settings, "task", "system", &json!({ "b": 2, "a": 1 }));
    settings.base_url = Some("http://localhost:3273/v1".into());
    let other = cache_key(&settings, "task", "system", &json!({ "a": 1, "b": 2 }));
    assert_eq!(first, same);
    assert_ne!(first, other);
    assert_eq!(first.len(), 64);
}

#[tokio::test]
async fn ai_starts_disabled_and_only_a_selected_model_decides() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("ai.sqlite"))
        .await
        .unwrap();
    let settings = Settings::read(&db).await.unwrap();
    assert!(!settings.enabled);
    assert!(!settings.usable());
    assert_eq!(settings.masked_key(), None);
    assert_eq!(
        settings.endpoint(),
        "https://api.openai.com/v1/chat/completions"
    );
    sqlx::query("UPDATE ai_settings SET enabled=1 WHERE id=1")
        .execute(&db)
        .await
        .unwrap();
    let settings = Settings::read(&db).await.unwrap();
    assert!(!settings.usable());
    sqlx::query("UPDATE ai_settings SET model='llama3' WHERE id=1")
        .execute(&db)
        .await
        .unwrap();
    assert!(Settings::read(&db).await.unwrap().usable());
}

#[tokio::test]
async fn a_disabled_ai_returns_no_decision_and_the_caller_keeps_its_algorithm() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("ai.sqlite"))
        .await
        .unwrap();
    let settings = Settings::read(&db).await.unwrap();
    let artist = |id: &str, name: &str| crate::metadata::deezer::DiscoveryArtist {
        id: id.to_owned(),
        name: name.to_owned(),
        artwork: None,
        release_count: None,
    };
    let release = crate::catalog::artist_evidence::Release {
        title: "test".into(),
        kind: "album".into(),
        date: None,
        standard_id: None,
        tracks: vec![],
    };
    let album = crate::metadata::deezer::DiscoveryAlbum {
        import_track_count: None,
        id: "album-1".to_owned(),
        title: "Кто если не мы".to_owned(),
        artist: Some(artist("artist-1", "Мельница")),
        artwork: None,
        release_date: Some("2004".to_owned()),
        release_type: Some("album".to_owned()),
    };
    assert_eq!(
        decisions::artist(
            &db,
            &settings,
            &artist("a", "Мельница"),
            &release,
            &artist("b", "Melnitsa"),
            &release
        )
        .await,
        None
    );
    assert_eq!(
        decisions::album(&db, &settings, &album, &album, &release, &release).await,
        None
    );
}

#[tokio::test]
async fn the_decision_cache_round_trips_purges_stale_rows_and_stays_bounded() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("ai.sqlite"))
        .await
        .unwrap();
    let now = crate::auth::now_ms().unwrap();
    let value = json!({ "verdict": "match" });
    cache::put(&db, "k1", &value, now).await;
    let hit: Option<serde_json::Value> = cache::get(&db, "k1", now).await;
    assert_eq!(hit, Some(value.clone()));
    assert_eq!(
        cache::get::<serde_json::Value>(&db, "k1", now + CACHE_TTL_MS + 1).await,
        None
    );
    // A stored row whose expiry already passed reads as a miss.
    sqlx::query("INSERT INTO ai_decisions VALUES (?,?,?,?)")
        .bind("stale")
        .bind(value.to_string())
        .bind(now - 2)
        .bind(now - 1)
        .execute(&db)
        .await
        .unwrap();
    assert_eq!(
        cache::get::<serde_json::Value>(&db, "stale", now).await,
        None
    );
    for index in 0..2048 {
        cache::put(&db, &format!("filler-{index}"), &value, now).await;
    }
    let rows: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM ai_decisions")
        .fetch_one(&db)
        .await
        .unwrap();
    assert!(rows <= 2048, "cache grew past its bound: {rows}");
    let fresh: Option<serde_json::Value> = cache::get(&db, "k1", now).await;
    assert_eq!(
        fresh,
        Some(value),
        "the newest decision must survive the cap"
    );
}

#[tokio::test]
async fn invalid_votes_are_not_cached_or_promoted() {
    let _gate = crate::ai::TEST_MODEL_GATE.lock().await;
    use crate::metadata::{resolver::Evidence, Recording};
    use axum::{routing::post, Json, Router};
    use std::sync::{
        atomic::{AtomicUsize, Ordering},
        Arc,
    };
    use uuid::Uuid;

    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("votes.sqlite"))
        .await
        .unwrap();
    let id = Uuid::new_v4();
    let live = Uuid::new_v4();
    let candidate = |id: Uuid, title: &str| -> Recording {
        serde_json::from_value(json!({"id":id,"title":title,"length":180000,
        "artist-credit":[{"name":"Artist","artist":{"id":Uuid::new_v4(),"name":"Artist"}}]}))
        .unwrap()
    };
    let candidates = [candidate(id, "Song"), candidate(live, "Song (Live)")];
    let evidence = Evidence {
        title: "Song",
        artists: &["Artist".into()],
        duration_ms: Some(180000),
        version: None,
        verified_mbid: None,
    };
    let count = Arc::new(AtomicUsize::new(0));
    let calls = count.clone();
    let app = Router::new().route(
        "/v1/chat/completions",
        post(move |Json(body): Json<serde_json::Value>| {
            let n = calls.fetch_add(1, Ordering::SeqCst);
            async move {
                if n >= 4 {
                    let input: serde_json::Value =
                        serde_json::from_str(body["messages"][1]["content"].as_str().unwrap())
                            .unwrap();
                    assert_eq!(input["pairs"].as_array().unwrap().len(), 1);
                    assert_eq!(input["cards"].as_array().unwrap().len(), 2);
                    assert_eq!(input["pairs"][0], json!({"index":0,"left":0,"right":1}));
                    let reply = json!({"duplicates": if n == 4 { vec![7] } else { vec![0] }});
                    return Json(json!({"choices":[{"message":{"content":reply.to_string()}}]}));
                }
                let (mbid, confidence) = match n {
                    0 => (Uuid::new_v4(), 1.0),
                    1 => (live, 1.0),
                    2 => (id, 7.0),
                    _ => (id, 0.95),
                };
                let reply = json!({"verdict":"match","mbid":mbid,"confidence":confidence});
                Json(json!({"choices":[{"message":{"content":reply.to_string()}}]}))
            }
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let settings = Settings {
        version: 1,
        enabled: true,
        model: Some("test".into()),
        api_key: None,
        base_url: Some(format!("http://{}/v1", listener.local_addr().unwrap())),
    };
    let task = tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    for expected in [None, None, None, Some(id), Some(id)] {
        assert_eq!(
            decisions::recording(&db, &settings, &evidence, &candidates).await,
            expected
        );
    }
    assert_eq!(count.load(Ordering::SeqCst), 4);
    let release = crate::catalog::artist_evidence::Release {
        title: "Title".into(),
        kind: "single".into(),
        date: Some("2026-09-09".into()),
        standard_id: None,
        tracks: vec![crate::catalog::artist_evidence::Track {
            title: "Title".into(),
            position: (1, 1),
            duration_ms: 180_000,
            credits: vec!["Artist".into()],
            isrc: None,
        }],
    };
    let card = |id: &str| crate::metadata::deezer::DiscoveryAlbum {
        import_track_count: None,
        id: id.into(),
        title: release.title.clone(),
        artist: None,
        artwork: None,
        release_date: release.date.clone(),
        release_type: Some(release.kind.clone()),
    };
    let (a, b) = (card("101"), card("ne-a-21"));
    let pairs = [(&a, &b)];
    assert_eq!(
        decisions::album_page(&db, &settings, &pairs, &[]).await,
        None
    );
    assert_eq!(
        decisions::album_page(&db, &settings, &pairs, &[]).await,
        Some(vec![0])
    );
    assert_eq!(
        decisions::album_page(&db, &settings, &pairs, &[]).await,
        Some(vec![0])
    );
    assert_eq!(count.load(Ordering::SeqCst), 6);
    task.abort();
}

#[tokio::test]
async fn forced_analysis_bypasses_only_its_own_ai_cache_reads() {
    let root = tempfile::tempdir().unwrap();
    let db = crate::open_database(&root.path().join("force-ai.sqlite"))
        .await
        .unwrap();
    let now = crate::auth::now_ms().unwrap();
    let earlier = json!({"same_artist":false});
    cache::put(&db, "artist", &earlier, now).await;
    cache::fresh(async {
        assert_eq!(cache::get::<Value>(&db, "artist", now).await, None);
        let regular = tokio::spawn({
            let db = db.clone();
            async move { cache::get::<Value>(&db, "artist", now).await }
        });
        assert_eq!(regular.await.unwrap(), Some(earlier.clone()));
        cache::put(&db, "artist", &json!({"same_artist":true}), now).await;
    })
    .await;
    assert_eq!(
        cache::get::<Value>(&db, "artist", now).await,
        Some(json!({"same_artist":true}))
    );
}

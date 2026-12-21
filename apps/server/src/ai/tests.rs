use serde_json::json;

use super::{cache, cache_key, decisions, mask, Settings, CACHE_TTL_MS};

#[test]
fn the_api_key_only_shows_its_last_characters() {
    assert_eq!(mask(None), None);
    assert_eq!(mask(Some("")), Some("••••".to_owned()));
    assert_eq!(mask(Some("sk-1234abcd")), Some("••••abcd".to_owned()));
    assert_eq!(mask(Some("abc")), Some("••••abc".to_owned()));
}

#[test]
fn the_cache_key_follows_model_task_and_canonical_request() {
    let first = cache_key("m", "task", &json!({ "a": 1, "b": 2 }));
    let same = cache_key("m", "task", &json!({ "b": 2, "a": 1 }));
    let other = cache_key("m2", "task", &json!({ "a": 1, "b": 2 }));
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
    let album = crate::metadata::deezer::DiscoveryAlbum {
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
            "deezer",
            &artist("b", "Melnitsa"),
            "yandex"
        )
        .await,
        None
    );
    assert_eq!(decisions::album(&db, &settings, &album, &album).await, None);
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

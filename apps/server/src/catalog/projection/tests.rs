use serde_json::json;
use uuid::Uuid;

use super::*;

#[tokio::test]
async fn verified_evidence_is_visible_in_catalog_and_incremental_sync() {
    let dir = tempfile::tempdir().unwrap();
    let db = crate::open_database(&dir.path().join("projection.sqlite"))
        .await
        .unwrap();
    let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
    let recording = Uuid::new_v4().to_string();
    let artist = Uuid::new_v4().to_string();
    sqlx::query("INSERT INTO recordings (id,title,sort_key,duration_ms,version_kind,added_at,revision) VALUES (?,'Song','song',180000,'unknown',0,1)")
        .bind(&recording).execute(&mut *tx).await.unwrap();
    sqlx::query("INSERT INTO artists (id,name,sort_key,created_at) VALUES (?,'Artist','artist',0)")
        .bind(&artist)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO recommendation_seed_artist_hints VALUES (?,?)")
        .bind(&recording)
        .bind(&artist)
        .execute(&mut *tx)
        .await
        .unwrap();
    let before = serde_json::to_value(
        super::super::resolve_track(&mut tx, &recording)
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(before["artists"], json!([]));
    assert_eq!(before["metadata"]["status"], "incomplete");
    sqlx::query("INSERT INTO discovery_artist_identities VALUES ('456',?,NULL)")
        .bind(&artist)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO recommendation_recording_hints VALUES (?,'123',?,100)")
        .bind(&recording)
        .bind(&artist)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("INSERT INTO metadata_evidence (id,kind,entity_id,field,value,origin,confidence,observed_at) VALUES (?,'recording',?,'metadata',?,'deezer',1,100)")
        .bind(Uuid::new_v4().to_string()).bind(&recording)
        .bind(json!({"discovery_id":"123","album_id":"789","album_title":"Album"}).to_string())
        .execute(&mut *tx).await.unwrap();
    publish_update(&mut tx, &recording, 100).await.unwrap();
    let after = serde_json::to_value(
        super::super::resolve_track(&mut tx, &recording)
            .await
            .unwrap()
            .unwrap(),
    )
    .unwrap();
    assert_eq!(after["artists"][0]["name"], "Artist");
    assert_eq!(after["artists"][0]["discovery_id"], "456");
    assert_eq!(after["metadata"]["revision"], 2);
    assert_eq!(after["metadata"]["status"], "provider");
    assert_eq!(after["metadata"]["album_title"], "Album");
    let payload: String = sqlx::query_scalar(
        "SELECT payload FROM change_log WHERE kind='recording' AND entity_key=? AND version=2",
    )
    .bind(&recording)
    .fetch_one(&mut *tx)
    .await
    .unwrap();
    assert_eq!(
        serde_json::from_str::<serde_json::Value>(&payload).unwrap(),
        after
    );
    let canonical: i64 = sqlx::query_scalar("SELECT count(*) FROM recording_credits")
        .fetch_one(&mut *tx)
        .await
        .unwrap();
    assert_eq!(canonical, 0);
    tx.commit().await.unwrap();
}

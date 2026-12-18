use super::*;
use serde_json::json;

async fn fixture() -> SqliteConnection {
    let mut db = SqliteConnection::connect("sqlite::memory:").await.unwrap();
    sqlx::raw_sql(
        "CREATE TABLE managed_audio (recording_id TEXT PRIMARY KEY, catalog_payload TEXT);
         CREATE TABLE cached_entities (kind TEXT, entity_id TEXT, payload TEXT, PRIMARY KEY(kind, entity_id));
         CREATE TABLE provider_observations (device_id TEXT, recording_id TEXT, display_metadata TEXT);",
    )
    .execute(&mut db)
    .await
    .unwrap();
    db
}

async fn entity(db: &mut SqliteConnection, kind: &str, id: &str, payload: serde_json::Value) {
    sqlx::query("INSERT INTO cached_entities VALUES (?,?,?)")
        .bind(kind)
        .bind(id)
        .bind(payload.to_string())
        .execute(db)
        .await
        .unwrap();
}

async fn release(
    db: &mut SqliteConnection,
    id: &str,
    artist: &str,
    discovery: &str,
    group: &str,
    tracks: &[&str],
) {
    entity(db, "release", id, json!({
        "release": {
            "type": "album", "title": "Same album title", "discovery_id": discovery, "group_id": group,
            "artists": [{ "name": "Becko", "discovery_id": artist }]
        },
        "tracks": tracks.iter().map(|id| json!({"recording_id": id})).collect::<Vec<_>>()
    })).await;
}

async fn downloads(db: &mut SqliteConnection, after: &str) -> Vec<String> {
    albums(db, "123", after, Uuid::nil())
        .await
        .unwrap()
        .into_iter()
        .map(|(id, _)| id)
        .collect()
}

#[tokio::test]
async fn includes_two_albums_when_one_matches_download_metadata_not_a_cached_tracklist() {
    let mut db = fixture().await;
    sqlx::raw_sql(
        r#"INSERT INTO managed_audio VALUES ('old-track',NULL),('file','{"metadata":{"discovery_album_id":"320"}}');
           INSERT INTO provider_observations VALUES ('00000000-0000-0000-0000-000000000000','missing','{"album_id":"401"}');
           INSERT INTO provider_observations VALUES ('11111111-1111-1111-1111-111111111111','file','{"album_id":"402"}');"#,
    )
    .execute(&mut db)
    .await
    .unwrap();

    entity(
        &mut db,
        "recording_redirect",
        "old-track",
        json!({"recording_id":"first"}),
    )
    .await;
    release(
        &mut db,
        "inner-self",
        "123",
        "300",
        "group-a",
        &["missing", "first"],
    )
    .await;
    release(&mut db, "you-are-not-alone", "123", "320", "group-b", &[]).await;
    release(&mut db, "namesake", "456", "450", "group-c", &["first"]).await;
    release(&mut db, "saved-only", "123", "401", "group-d", &["missing"]).await;
    release(
        &mut db,
        "other-device",
        "123",
        "402",
        "group-e",
        &["missing"],
    )
    .await;
    entity(&mut db, "save_album", "group-d", json!({"active":true})).await;

    assert_eq!(
        downloads(&mut db, "").await,
        ["inner-self", "you-are-not-alone"]
    );
    assert_eq!(
        downloads(&mut db, "inner-self").await,
        ["you-are-not-alone"]
    );

    sqlx::query("DELETE FROM managed_audio")
        .execute(&mut db)
        .await
        .unwrap();
    assert!(downloads(&mut db, "").await.is_empty());
}

#[tokio::test]
async fn picks_playable_edition_and_resolves_old_track_ids_and_device_observations() {
    let mut db = fixture().await;
    sqlx::raw_sql(
        r#"INSERT INTO managed_audio VALUES ('new',NULL),('file',NULL);
           INSERT INTO provider_observations VALUES ('00000000-0000-0000-0000-000000000000','file','{"album_id":"510"}');"#,
    )
    .execute(&mut db)
    .await
    .unwrap();

    entity(
        &mut db,
        "recording_redirect",
        "old",
        json!({"recording_id":"new"}),
    )
    .await;
    entity(
        &mut db,
        "recording",
        "new",
        json!({"metadata":{"release_id":"a-saved-edition"}}),
    )
    .await;
    release(&mut db, "a-saved-edition", "123", "490", "group-a", &[]).await;
    release(
        &mut db,
        "b-downloaded-edition",
        "123",
        "500",
        "group-a",
        &["old"],
    )
    .await;
    release(&mut db, "from-observation", "123", "510", "group-b", &[]).await;

    assert_eq!(
        downloads(&mut db, "").await,
        ["b-downloaded-edition", "from-observation"]
    );
}

#[tokio::test]
async fn uses_exact_discovery_recording_id_when_the_native_uuid_differs() {
    let mut db = fixture().await;
    sqlx::query(
        r#"INSERT INTO managed_audio VALUES ('file','{"metadata":{"discovery_id":"700"}}')"#,
    )
    .execute(&mut db)
    .await
    .unwrap();
    entity(
        &mut db,
        "recording",
        "canonical",
        json!({"metadata":{"discovery_id":"700"}}),
    )
    .await;
    entity(
        &mut db,
        "recording",
        "namesake",
        json!({"metadata":{"discovery_id":"701"}}),
    )
    .await;
    release(
        &mut db,
        "downloaded",
        "123",
        "510",
        "group-a",
        &["canonical"],
    )
    .await;
    release(
        &mut db,
        "unavailable",
        "123",
        "520",
        "group-b",
        &["namesake"],
    )
    .await;

    assert_eq!(downloads(&mut db, "").await, ["downloaded"]);
}

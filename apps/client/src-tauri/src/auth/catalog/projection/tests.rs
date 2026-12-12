use super::*;

#[tokio::test]
async fn batch_reads_updated_catalog_metadata_without_audio_or_network() {
    let dir = tempfile::tempdir().unwrap();
    let mut db = crate::auth::sync_snapshot::open_database(&dir.path().join("projection.sqlite"))
        .await
        .unwrap();
    let old = Uuid::new_v4();
    let recording = Uuid::new_v4();
    let artist = Uuid::new_v4();
    let body = json!({
        "id":recording,"title":"Song","version_kind":"unknown","artists":[{"id":artist,"name":"Artist"}],
        "metadata":{"revision":2,"status":"provider","album_title":"Album","discovery_id":"123"}
    });
    sqlx::query("INSERT INTO cached_entities VALUES ('recording',?,2,?)")
        .bind(recording.to_string())
        .bind(body.to_string())
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO cached_entities VALUES ('recording_redirect',?,1,?)")
        .bind(old.to_string())
        .bind(json!({"recording_id":recording}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    let missing = Uuid::new_v4();
    let result = read_batch(&mut db, Uuid::new_v4(), &[old, recording, missing])
        .await
        .unwrap();
    assert_eq!(result.len(), 2);
    assert_eq!(
        serde_json::to_value(&result[&old.to_string()]).unwrap(),
        body
    );
    assert_eq!(
        serde_json::to_value(&result[&recording.to_string()]).unwrap(),
        body
    );
}

use super::*;

#[tokio::test]
async fn discovery_lookup_uses_exact_ids_and_rejects_ambiguous_recordings() {
    let root = tempfile::tempdir().unwrap();
    let mut db = crate::auth::sync_snapshot::open_database(&root.path().join("profile.sqlite"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let old = Uuid::new_v4().to_string();
    let canonical = Uuid::new_v4().to_string();
    for id in [&old, &canonical] {
        sqlx::query("INSERT INTO cached_entities VALUES ('recording', ?, 1, ?)")
            .bind(id)
            .bind(
                serde_json::json!({"id": id, "metadata": {"discovery_id": "123"}}).to_string(),
            )
            .execute(&mut db)
            .await
            .unwrap();
    }
    assert!(discovery_recording_id(&mut db, device, "123")
        .await
        .unwrap()
        .is_none());
    sqlx::query("INSERT INTO cached_entities VALUES ('recording_redirect', ?, 1, ?)")
        .bind(&old)
        .bind(serde_json::json!({"recording_id": canonical}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    assert_eq!(
        discovery_recording_id(&mut db, device, "123")
            .await
            .unwrap(),
        Some(canonical)
    );
    assert!(discovery_recording_id(&mut db, device, "124")
        .await
        .unwrap()
        .is_none());
}

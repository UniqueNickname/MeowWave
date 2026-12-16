use super::*;

#[tokio::test]
async fn discovery_lookup_uses_exact_ids_and_rejects_ambiguous_recordings() {
    let root = tempfile::tempdir().unwrap();
    let mut db = crate::library::profile_db::open_database(&root.path().join("profile.sqlite"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let old = Uuid::new_v4().to_string();
    let canonical = Uuid::new_v4().to_string();
    for id in [&old, &canonical] {
        sqlx::query("INSERT INTO cached_entities VALUES ('recording', ?, 1, ?)")
            .bind(id)
            .bind(serde_json::json!({"id": id, "metadata": {"discovery_id": "123"}}).to_string())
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

#[tokio::test]
async fn discovery_lookup_resolves_another_edition_from_its_recording_redirect() {
    let root = tempfile::tempdir().unwrap();
    let mut db = crate::library::profile_db::open_database(&root.path().join("profile.sqlite"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let canonical = Uuid::new_v4().to_string();
    let single = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        b"meowwave/discovery/deezer/recording/2630106122",
    );
    sqlx::query("INSERT INTO cached_entities VALUES ('recording', ?, 1, ?), ('recording_redirect', ?, 1, ?)")
        .bind(&canonical)
        .bind(serde_json::json!({"id": canonical, "metadata": {"discovery_id": "2804347642"}}).to_string())
        .bind(single.to_string())
        .bind(serde_json::json!({"recording_id": canonical}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    for edition in ["2630106122", "2804347642"] {
        assert_eq!(
            discovery_recording_id(&mut db, device, edition)
                .await
                .unwrap(),
            Some(canonical.clone())
        );
    }
}

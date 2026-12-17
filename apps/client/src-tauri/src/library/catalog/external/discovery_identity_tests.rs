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

#[tokio::test]
async fn batched_discovery_reuses_canonical_projection_and_preserves_uncertainty() {
    use super::discovery_state::{read_states, DiscoveryState};

    let root = tempfile::tempdir().unwrap();
    let mut db = crate::library::profile_db::open_database(&root.path().join("profile.sqlite"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let canonical = Uuid::new_v4();
    let edition = Uuid::new_v5(
        &Uuid::NAMESPACE_URL,
        b"meowwave/discovery/deezer/recording/126",
    );
    for (id, external) in [
        (canonical, "123"),
        (Uuid::new_v4(), "124"),
        (Uuid::new_v4(), "124"),
    ] {
        sqlx::query("INSERT INTO cached_entities VALUES ('recording', ?, 1, ?)")
            .bind(id.to_string())
            .bind(
                serde_json::json!({
                    "id": id, "title": "Same title", "artists": [], "version_kind": "unknown",
                    "metadata": {"discovery_id": external}
                })
                .to_string(),
            )
            .execute(&mut db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO cached_entities VALUES ('recording_redirect', ?, 1, ?)")
        .bind(edition.to_string())
        .bind(serde_json::json!({"recording_id":canonical}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    let ids = ["123", "124", "125", "126", "123"].map(str::to_owned);
    let result = read_states(&mut db, device, &ids).await.unwrap();
    assert_eq!(result.len(), 4);
    assert!(matches!(&result["124"], DiscoveryState::Ambiguous));
    assert!(matches!(&result["125"], DiscoveryState::Missing));
    for id in ["123", "126"] {
        assert!(matches!(&result[id], DiscoveryState::Known { recording }
            if recording.id == canonical && recording.like.is_none()));
    }
    sqlx::query("INSERT INTO sync_state (scope,cursor,written_at,include_likes) VALUES ('library','snapshot',0,1)")
        .execute(&mut db).await.unwrap();
    let operation = Uuid::new_v4();
    crate::library::likes::enqueue(&mut db, canonical, operation, true)
        .await
        .unwrap();
    let pending = read_states(&mut db, device, &ids).await.unwrap();
    assert!(
        matches!(&pending["126"], DiscoveryState::Known { recording }
        if matches!(&recording.like, Some(like) if like.active && like.pending && !like.conflict))
    );
    sqlx::query("UPDATE outbox SET state = 'conflict' WHERE op_id = ?")
        .bind(operation.to_string())
        .execute(&mut db)
        .await
        .unwrap();
    let conflict = read_states(&mut db, device, &ids).await.unwrap();
    assert!(
        matches!(&conflict["123"], DiscoveryState::Known { recording }
        if matches!(&recording.like, Some(like) if like.conflict && !like.pending))
    );
    assert!(read_states(&mut db, device, &vec!["123".to_owned(); 101])
        .await
        .is_err());
    assert!(read_states(&mut db, device, &["0123".to_owned()])
        .await
        .is_err());
}

#[tokio::test]
async fn downloaded_discovery_can_queue_explicit_like_before_snapshot_without_search() {
    use super::discovery_state::queue_like;
    let root = tempfile::tempdir().unwrap();
    let mut db = crate::library::profile_db::open_database(&root.path().join("profile.sqlite"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let other_device = Uuid::new_v4();
    let canonical = Uuid::new_v4();
    for (owner, key) in [(device, "123"), (other_device, "124")] {
        sqlx::query(
            "INSERT INTO provider_observations
             (device_id,provider,external_key,operation_id,payload,recording_id,display_metadata)
             VALUES (?,'soundcloud',?,?,?,?,'{\"discovery_id\":\"123\"}')",
        )
        .bind(owner.to_string())
        .bind(key)
        .bind(Uuid::new_v4().to_string())
        .bind(serde_json::json!({"title":"A locally saved track"}).to_string())
        .bind(canonical.to_string())
        .execute(&mut db)
        .await
        .unwrap();
    }
    assert_eq!(
        queue_like(&mut db, device, "123".into()).await.unwrap(),
        Some(canonical)
    );
    let intents = |rows: Vec<(String, Option<String>)>| {
        rows.into_iter()
            .collect::<std::collections::HashMap<_, _>>()
    };
    let query = "SELECT device_id,like_op FROM provider_observations";
    let first = intents(sqlx::query_as(query).fetch_all(&mut db).await.unwrap());
    assert!(first[&device.to_string()].is_some());
    assert!(first[&other_device.to_string()].is_none());
    assert_eq!(
        queue_like(&mut db, device, "123".into()).await.unwrap(),
        Some(canonical)
    );
    assert_eq!(
        intents(sqlx::query_as(query).fetch_all(&mut db).await.unwrap()),
        first
    );
    assert_eq!(
        queue_like(&mut db, device, "125".into()).await.unwrap(),
        None
    );

    let conflict = Uuid::new_v4();
    sqlx::query("INSERT INTO cached_entities VALUES ('recording',?,1,'{\"metadata\":{\"discovery_id\":\"123\"}}')")
        .bind(conflict.to_string()).execute(&mut db).await.unwrap();
    assert_eq!(
        queue_like(&mut db, device, "123".into()).await,
        Err(AuthError::SyncConflict)
    );
    assert_eq!(
        intents(sqlx::query_as(query).fetch_all(&mut db).await.unwrap()),
        first
    );
}

#[tokio::test]
async fn discovery_likes_use_the_only_exact_downloaded_recording_without_guessing() {
    use super::discovery_state::{queue_like, read_states, DiscoveryState};

    let root = tempfile::tempdir().unwrap();
    let mut db = crate::library::profile_db::open_database(&root.path().join("profile.sqlite"))
        .await
        .unwrap();
    let device = Uuid::new_v4();
    let downloaded = Uuid::new_v4();
    let other = Uuid::new_v4();
    let old = Uuid::new_v4();
    for id in [downloaded, other] {
        sqlx::query("INSERT INTO cached_entities VALUES ('recording',?,1,?)")
            .bind(id.to_string())
            .bind(
                serde_json::json!({
                    "id": id, "title": "Same title", "artists": [], "version_kind": "unknown",
                    "metadata": {"discovery_id": "123"}
                })
                .to_string(),
            )
            .execute(&mut db)
            .await
            .unwrap();
    }
    sqlx::query("INSERT INTO cached_entities VALUES ('recording_redirect',?,1,?)")
        .bind(old.to_string())
        .bind(serde_json::json!({"recording_id":downloaded}).to_string())
        .execute(&mut db)
        .await
        .unwrap();
    let save = "INSERT INTO managed_audio
        (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,relative_path)
        VALUES (?,?,'Test song',32,zeroblob(32),1000,0,?)";
    sqlx::query(save)
        .bind(old.to_string())
        .bind(Uuid::new_v4().to_string())
        .bind("first.m4a")
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO sync_state (scope,cursor,written_at,include_likes) VALUES ('library','test',0,1)")
        .execute(&mut db).await.unwrap();

    let ids = ["123".to_owned()];
    let result = read_states(&mut db, device, &ids).await.unwrap();
    assert!(
        matches!(&result["123"], DiscoveryState::Known { recording } if recording.id == downloaded)
    );
    assert_eq!(
        queue_like(&mut db, device, "123".into()).await.unwrap(),
        Some(downloaded)
    );
    let wrote: String = sqlx::query_scalar("SELECT entity_id FROM outbox WHERE kind='like'")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(wrote, downloaded.to_string());

    // Generic playback continues to reject the ambiguous provider identity.
    assert!(discovery_recording_id(&mut db, device, "123")
        .await
        .unwrap()
        .is_none());
    sqlx::query(save)
        .bind(other.to_string())
        .bind(Uuid::new_v4().to_string())
        .bind("second.m4a")
        .execute(&mut db)
        .await
        .unwrap();
    let result = read_states(&mut db, device, &ids).await.unwrap();
    assert!(matches!(&result["123"], DiscoveryState::Ambiguous));
    assert_eq!(
        queue_like(&mut db, device, "123".into()).await,
        Err(AuthError::SyncConflict)
    );
}

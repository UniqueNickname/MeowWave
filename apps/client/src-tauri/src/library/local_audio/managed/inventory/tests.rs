use super::*;

#[tokio::test]
async fn inventory_stamp_is_transactional_and_rollbacks_keep_the_prior_stamp() {
    let fixture = tempfile::tempdir().unwrap();
    let path = fixture.path().join("catalog.sqlite3");
    let mut db = profile_db::open_database(&path).await.unwrap();
    let original = revision(&mut db).await.unwrap();
    let mut tx = db.begin().await.unwrap();
    sqlx::query("INSERT INTO cached_entities(kind,entity_id,version,payload) VALUES('recording','track',1,'{\"title\":\"Song\"}')")
        .execute(&mut *tx).await.unwrap();
    let pending = revision(&mut tx).await.unwrap();
    assert_ne!(pending, original);
    tx.rollback().await.unwrap();
    assert_eq!(revision(&mut db).await.unwrap(), original);
    sqlx::query("INSERT INTO cached_entities(kind,entity_id,version,payload) VALUES('recording_redirect','old',1,'{\"recording_id\":\"track\"}')")
        .execute(&mut db).await.unwrap();
    assert_ne!(revision(&mut db).await.unwrap(), original);
}

#[test]
fn checks_real_files_but_never_trusts_wrong_size_or_modified_contents() {
    let directory = tempfile::tempdir().unwrap();
    let subdir = directory.path().join("Artist").join("Album");
    fs::create_dir_all(&subdir).unwrap();
    let path = subdir.join("track.wav");
    fs::write(&path, b"verified").unwrap();
    let (size_bytes, sha256) = digest(&path).unwrap();
    let asset = ManagedAudio {
        recording_id: Uuid::new_v4().to_string(),
        asset_id: Uuid::new_v4().to_string(),
        title: "Track".into(),
        size_bytes,
        sha256,
        duration_ms: 1000,
        saved_at: 0,
        extension: "wav".into(),
        relative_path: "Artist/Album/track.wav".into(),
        provenance: None,
        legacy_source_provider: None,
        audio_quality: None,
        declared_import_origin: None,
    };
    assert!(present(directory.path(), &asset));
    fs::write(&path, b"tampered").unwrap();
    assert!(!present(directory.path(), &asset));
    fs::write(&path, b"short").unwrap();
    assert!(!present(directory.path(), &asset));
    fs::remove_file(&path).unwrap();
    assert!(!present(directory.path(), &asset));
}

#[tokio::test]
async fn batched_display_preserves_projection_placement_and_alias_keys() {
    let fixture = tempfile::tempdir().unwrap();
    let mut db = profile_db::open_database(&fixture.path().join("view.sqlite3"))
        .await
        .unwrap();
    let canonical = Uuid::new_v4().to_string();
    let alias = Uuid::new_v4().to_string();
    let device = Uuid::new_v4();
    let other = Uuid::new_v4();
    sqlx::query("INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,extension,relative_path) VALUES (?,'asset','File title',16,zeroblob(32),1000,1,'wav','Artist/Album/track.wav')")
        .bind(&canonical).execute(&mut db).await.unwrap();
    for (kind, id, payload) in [
        (
            "recording",
            canonical.as_str(),
            serde_json::json!({
                "id": canonical, "title": "Canonical title", "duration_ms": 1000,
                "artists": [], "version_kind":"unknown",
            }),
        ),
        (
            "recording_redirect",
            alias.as_str(),
            serde_json::json!({"recording_id":canonical}),
        ),
        (
            "release",
            "single",
            serde_json::json!({"release":{"title":"Single","type":"single"},"tracks":[{"recording_id":canonical}]}),
        ),
        (
            "release",
            "album",
            serde_json::json!({"release":{"title":"Album","type":"album"},"tracks":[{"recording_id":canonical}]}),
        ),
    ] {
        sqlx::query(
            "INSERT INTO cached_entities (kind,entity_id,version,payload) VALUES (?,?,1,?)",
        )
        .bind(kind)
        .bind(id)
        .bind(payload.to_string())
        .execute(&mut db)
        .await
        .unwrap();
    }
    for (scope, key) in [(device, "correct"), (other, "foreign")] {
        sqlx::query("INSERT INTO provider_observations(device_id,provider,external_key,operation_id,recording_id,payload) VALUES (?,'youtube',?,?,?,'{\"title\":\"Observed\"}')")
            .bind(scope.to_string()).bind(key).bind(key).bind(&alias).execute(&mut db).await.unwrap();
    }
    sqlx::query("INSERT INTO discovery_source_hints(candidate_key,payload,observed_at) VALUES ('[\"77\",\"Band\",\"Song\"]','{\"provider\":\"youtube\",\"external_id\":\"correct\"}',1)")
        .execute(&mut db).await.unwrap();

    let list = assets(&mut db, -1).await.unwrap();
    let items = display::assemble(&mut db, device, list, false)
        .await
        .unwrap();
    let [(_, item)] = &items[..] else {
        panic!("expected exactly one managed recording")
    };
    assert_eq!(item.title.as_deref(), Some("Canonical title"));
    assert_eq!(item.album.as_deref(), Some("Album"));
    assert_eq!(item.artwork_key.as_deref(), Some("album"));
    assert_eq!(item.recovery_query.as_deref(), Some("Band Song"));
    assert!(item
        .identity_keys
        .iter()
        .any(|key| key == "external:youtube:correct"));
    assert!(item.identity_keys.iter().any(|key| key == "discovery:77"));
    assert!(!item
        .identity_keys
        .iter()
        .any(|key| key.ends_with(":foreign")));
    // An old malformed canonical card must not blank the registry.
    sqlx::query("UPDATE cached_entities SET payload='{}' WHERE kind='recording'")
        .execute(&mut db)
        .await
        .unwrap();
    let list = assets(&mut db, -1).await.unwrap();
    let repaired = display::assemble(&mut db, device, list, true)
        .await
        .unwrap();
    let [(asset, display)] = &repaired[..] else {
        panic!("the managed recording remains visible")
    };
    assert_eq!(
        display.title.as_deref().unwrap_or(&asset.title),
        "File title"
    );
    assert_eq!(display.album.as_deref(), Some("Album"));
}

#[tokio::test]
async fn priority_reads_only_the_requested_recordings() {
    let fixture = tempfile::tempdir().unwrap();
    let mut db = profile_db::open_database(&fixture.path().join("priority.sqlite3"))
        .await
        .unwrap();
    let first = Uuid::new_v4();
    let second = Uuid::new_v4();
    for (id, path) in [(first, "artist/first.wav"), (second, "artist/second.wav")] {
        sqlx::query("INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,extension,relative_path) VALUES (?,?,'Fixture',7,zeroblob(32),1000,1,'wav',?)")
            .bind(id.to_string()).bind(id.to_string()).bind(path)
            .execute(&mut db).await.unwrap();
    }
    let found = priority_assets(&mut db, &[first, Uuid::new_v4()])
        .await
        .unwrap();
    assert_eq!(found.len(), 1);
    assert_eq!(found[0].recording_id, first.to_string());
    assert!(priority_assets(&mut db, &[]).await.unwrap().is_empty());
}

use super::*;
use sqlx::Connection;

async fn fixture(root: &Path, id: Uuid, legacy: Option<&Path>) -> PathBuf {
    let source = directory_path(root, id, None);
    let mut db = crate::library::profile_db::open_database(&source.join("sync.sqlite"))
        .await
        .unwrap();
    sqlx::query("CREATE TABLE relocation_fixture (value TEXT NOT NULL)")
        .execute(&mut db)
        .await
        .unwrap();
    sqlx::query("INSERT INTO relocation_fixture VALUES ('retained')")
        .execute(&mut db)
        .await
        .unwrap();
    fs::create_dir_all(source.join("managed-audio")).unwrap();
    fs::write(source.join("managed-audio/stale.bin"), b"stale").unwrap();
    fs::create_dir_all(source.join("cache")).unwrap();
    fs::write(source.join("cache/cache.bin"), b"cache").unwrap();
    fs::write(source.join("yandex-test.dpapi"), b"synthetic ciphertext").unwrap();
    if let Some(base) = legacy {
        sqlx::query("INSERT INTO local_audio_directory (singleton,root,layout) VALUES (1,?,1)")
            .bind(base.to_str().unwrap())
            .execute(&mut db)
            .await
            .unwrap();
        let media = base.join(id.to_string());
        fs::create_dir_all(&media).unwrap();
        fs::write(media.join("managed.bin"), b"synthetic bytes").unwrap();
    }
    db.close().await.unwrap();
    source
}

fn pending(id: Uuid, old: Option<Location>, base: Option<PathBuf>, in_place: bool) -> Move {
    Move {
        version: 1,
        profile: id,
        old,
        target: Location::new(id, base, Uuid::new_v4()),
        phase: Phase::Pending,
        in_place,
        live_prepare: false,
        media: None,
        profile_digest: None,
        media_digest: None,
        stage_digest: None,
        error: None,
        cleanup_pending: false,
    }
}

async fn assert_profile(root: &Path, value: &Move) -> PathBuf {
    assert_eq!(
        read_location(root, value.profile).unwrap(),
        Some(value.target.clone())
    );
    let path = resolve(root, value.profile).unwrap();
    let mut db = crate::library::profile_db::open_database(&path)
        .await
        .unwrap();
    let retained: String = sqlx::query_scalar("SELECT value FROM relocation_fixture")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(retained, "retained");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM local_audio_directory")
        .fetch_one(&mut db)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    db.close().await.unwrap();
    let folder = path.parent().unwrap();
    assert_eq!(fs::read(folder.join("cache/cache.bin")).unwrap(), b"cache");
    assert_eq!(
        fs::read(folder.join("yandex-test.dpapi")).unwrap(),
        b"synthetic ciphertext"
    );
    folder.to_owned()
}

#[tokio::test]
async fn startup_moves_entire_profile_and_legacy_audio_then_returns_to_default() {
    let root = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let source = fixture(root.path(), id, Some(legacy.path())).await;
    let other = root
        .path()
        .join("profiles")
        .join(Uuid::new_v4().to_string());
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("secret.bin"), b"other").unwrap();
    fs::write(root.path().join("install.secret"), b"install").unwrap();
    let mut value = pending(id, None, Some(base.path().to_owned()), false);
    save(root.path(), &value).unwrap();
    prepare(root.path(), &mut value).await.unwrap();
    run_pending(root.path()).await;
    let folder = assert_profile(root.path(), &value).await;
    assert!(!source.exists());
    assert!(!legacy.path().join(id.to_string()).exists());
    assert_eq!(
        fs::read(folder.join("managed-audio/managed.bin")).unwrap(),
        b"synthetic bytes"
    );
    assert_eq!(
        fs::read(
            folder
                .join(format!("legacy-managed-audio-{}", value.target.movement))
                .join("stale.bin")
        )
        .unwrap(),
        b"stale"
    );
    assert_eq!(fs::read(other.join("secret.bin")).unwrap(), b"other");
    assert_eq!(
        fs::read(root.path().join("install.secret")).unwrap(),
        b"install"
    );
    let mut reset = pending(id, Some(value.target), None, false);
    save(root.path(), &reset).unwrap();
    prepare(root.path(), &mut reset).await.unwrap();
    run_pending(root.path()).await;
    assert_eq!(assert_profile(root.path(), &reset).await, source);
    assert!(!folder.exists());
    assert_eq!(
        fs::read(source.join("managed-audio/managed.bin")).unwrap(),
        b"synthetic bytes"
    );
}

#[tokio::test]
async fn startup_recovers_after_in_place_backup_rename() {
    let root = tempfile::tempdir().unwrap();
    let legacy = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let source = fixture(root.path(), id, Some(legacy.path())).await;
    let mut value = pending(id, None, None, true);
    save(root.path(), &value).unwrap();
    prepare(root.path(), &mut value).await.unwrap();
    let saved = backup(root.path(), &value).unwrap();
    fs::rename(&source, &saved).unwrap();
    assert!(resolve(root.path(), id).is_err());
    run_pending(root.path()).await;
    assert_eq!(assert_profile(root.path(), &value).await, source);
    assert!(!saved.exists());
    assert_eq!(
        fs::read(source.join("managed-audio/managed.bin")).unwrap(),
        b"synthetic bytes"
    );
}

#[tokio::test]
async fn startup_after_commit_does_not_replace_new_profile_or_changed_source() {
    let root = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let source = fixture(root.path(), id, None).await;
    let mut value = pending(id, None, Some(base.path().to_owned()), false);
    save(root.path(), &value).unwrap();
    prepare(root.path(), &mut value).await.unwrap();
    let target = destination(root.path(), &value);
    fs::rename(staging(&target, &value).unwrap(), &target).unwrap();
    write_json(&pointer_path(root.path(), id), &value.target).unwrap();
    fs::write(target.join("new.bin"), b"new").unwrap();
    fs::write(source.join("unverified.bin"), b"keep").unwrap();
    run_pending(root.path()).await;
    assert_profile(root.path(), &value).await;
    assert_eq!(fs::read(target.join("new.bin")).unwrap(), b"new");
    assert_eq!(fs::read(source.join("unverified.bin")).unwrap(), b"keep");
    assert!(read_move(root.path(), id).unwrap().unwrap().cleanup_pending);
}

#[tokio::test]
async fn conflicting_destination_leaves_authoritative_profile_intact() {
    let root = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let source = fixture(root.path(), id, None).await;
    let mut value = pending(id, None, Some(base.path().to_owned()), false);
    let target = destination(root.path(), &value);
    fs::create_dir_all(&target).unwrap();
    fs::write(target.join("user.bin"), b"user").unwrap();
    save(root.path(), &value).unwrap();
    assert_eq!(
        prepare(root.path(), &mut value).await.unwrap_err(),
        AudioError::DownloadDirectoryNotEmpty
    );
    run_pending(root.path()).await;
    assert_eq!(
        resolve(root.path(), id).unwrap(),
        source.join("sync.sqlite")
    );
    assert_eq!(
        read_move(root.path(), id).unwrap().unwrap().phase,
        Phase::Failed
    );
    assert_eq!(fs::read(target.join("user.bin")).unwrap(), b"user");
    assert_eq!(fs::read(source.join("cache/cache.bin")).unwrap(), b"cache");
}

#[tokio::test]
async fn same_legacy_base_consolidates_audio_and_offline_outbox_without_touching_other_profiles() {
    let root = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let source = fixture(root.path(), id, Some(base.path())).await;
    let other_id = Uuid::new_v4();
    let other = fixture(root.path(), other_id, None).await;
    let op_id = Uuid::new_v4().to_string();
    let edit = "{\"title\":\"Offline edit\"}";
    let mut db = crate::library::profile_db::open_database(&source.join("sync.sqlite"))
        .await
        .unwrap();
    sqlx::query("INSERT INTO outbox(op_id,kind,entity_id,base_version,payload) VALUES(?,'playlist_edit',?,2,?)")
        .bind(&op_id).bind(Uuid::new_v4().to_string()).bind(edit).execute(&mut db).await.unwrap();
    db.close().await.unwrap();
    let mut value = pending(id, None, Some(base.path().to_owned()), false);
    save(root.path(), &value).unwrap();
    prepare(root.path(), &mut value).await.unwrap();
    // Prepared stage is not authoritative. Interrupted before cutover, the
    // original database and its offline operation remain available.
    let path = resolve(root.path(), id).unwrap();
    assert_eq!(path, source.join("sync.sqlite"));
    let mut old = crate::library::profile_db::open_database(&path)
        .await
        .unwrap();
    let payload: String =
        sqlx::query_scalar("SELECT payload FROM outbox WHERE op_id=? AND state='pending'")
            .bind(&op_id)
            .fetch_one(&mut old)
            .await
            .unwrap();
    assert_eq!(payload, edit);
    old.close().await.unwrap();

    run_pending(root.path()).await;
    let folder = assert_profile(root.path(), &value).await;
    assert_eq!(folder, base.path().join("profiles").join(id.to_string()));
    assert_eq!(
        fs::read(folder.join("managed-audio/managed.bin")).unwrap(),
        b"synthetic bytes"
    );
    let mut new = crate::library::profile_db::open_database(&folder.join("sync.sqlite"))
        .await
        .unwrap();
    let payload: String =
        sqlx::query_scalar("SELECT payload FROM outbox WHERE op_id=? AND state='pending'")
            .bind(&op_id)
            .fetch_one(&mut new)
            .await
            .unwrap();
    assert_eq!(payload, edit);
    new.close().await.unwrap();
    assert_eq!(
        resolve(root.path(), other_id).unwrap(),
        other.join("sync.sqlite")
    );
    assert_eq!(fs::read(other.join("cache/cache.bin")).unwrap(), b"cache");
    assert!(!base.path().join(id.to_string()).exists());
}

#[tokio::test]
async fn relocation_preserves_the_complete_storage_transfer_receipt() {
    use crate::library::{
        catalog::storage::{recovery, tests::hex_digest},
        local_profile::ProfileScope,
        profile_db::{profile_key, profile_path},
    };
    use meowwave_native_music::audio_provenance::{AudioProvenance, Delivery};
    let root = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let origin = reqwest::Url::parse("https://server.example/").unwrap();
    let account = Uuid::new_v4();
    let id = profile_key(&origin, account);
    let source = fixture(root.path(), id, None).await;
    let device = Uuid::new_v4();
    let recording = Uuid::new_v4();
    let operation = Uuid::new_v4().to_string();
    let scope = ProfileScope {
        path: profile_path(root.path(), &origin, account).unwrap(),
        device,
    };
    let bytes = b"synthetic complete transfer fixture";
    let receipt = recovery::Receipt {
        device,
        operation_id: Some(operation.clone()),
        requested: recording,
        recording,
        title: "Test".into(),
        artist: None,
        object_key: hex_digest(bytes),
        size_bytes: bytes.len() as u64,
        mime_type: "audio/wav".into(),
        expected_ms: 1000,
        provenance: AudioProvenance::new(Delivery::Storage, None),
    };
    let stage = recovery::stage(&scope, &receipt).unwrap();
    fs::write(stage.path().join("audio.wav"), bytes).unwrap();
    let old_stage = stage.keep();
    assert!(recovery::list(&scope)[0].verified_digest().is_some());

    let mut value = pending(id, None, Some(base.path().to_owned()), false);
    save(root.path(), &value).unwrap();
    prepare(root.path(), &mut value).await.unwrap();
    run_pending(root.path()).await;

    let relocated = ProfileScope {
        path: profile_path(root.path(), &origin, account).unwrap(),
        device,
    };
    assert_eq!(
        relocated.path,
        destination(root.path(), &value).join("sync.sqlite")
    );
    assert!(!source.exists());
    assert!(!old_stage.exists());
    assert!(recovery::list(&scope).is_empty());
    let recovered = recovery::list(&relocated).pop().unwrap();
    assert_eq!(
        recovered.receipt.operation_id.as_deref(),
        Some(operation.as_str())
    );
    assert_eq!(recovered.receipt.recording, recording);
    assert_eq!(recovered.receipt.object_key, receipt.object_key);
    assert!(recovered.verified_digest().is_some());
    assert!(recovery::list(&ProfileScope {
        path: relocated.path,
        device: Uuid::new_v4(),
    })
    .is_empty());
}

#[tokio::test]
async fn live_prepare_reports_real_bytes_and_never_switches_before_confirmation() {
    let root = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let source = fixture(root.path(), id, None).await;
    let mut value = pending(id, None, Some(base.path().to_owned()), false);
    value.live_prepare = true;
    save(root.path(), &value).unwrap();
    let mut events = Vec::new();
    prepare::prepare_with_progress(root.path(), &mut value, |event| {
        events.push(serde_json::to_value(event).unwrap());
    })
    .await
    .unwrap();
    assert_eq!(events[0]["phase"], "preparing");
    let last_copy = events
        .iter()
        .rev()
        .find(|event| event["phase"] == "copying")
        .unwrap();
    assert_eq!(last_copy["files_done"], last_copy["files_total"]);
    assert_eq!(last_copy["bytes_done"], last_copy["bytes_total"]);
    assert!(last_copy["bytes_total"].as_u64().unwrap() > 0);
    assert_eq!(events.last().unwrap()["phase"], "verifying");
    assert_eq!(
        resolve(root.path(), id).unwrap(),
        source.join("sync.sqlite")
    );
    assert!(source.exists());
    assert!(!destination(root.path(), &value).exists());
    // Closing/crashing without confirming must not silently switch or copy
    // again on startup. The old profile remains untouched.
    run_pending(root.path()).await;
    assert_eq!(
        resolve(root.path(), id).unwrap(),
        source.join("sync.sqlite")
    );
    assert_eq!(
        read_move(root.path(), id).unwrap().unwrap().phase,
        Phase::Failed
    );
}

#[tokio::test]
async fn confirmed_cutover_keeps_old_copy_until_post_start_cleanup() {
    let root = tempfile::tempdir().unwrap();
    let base = tempfile::tempdir().unwrap();
    let id = Uuid::new_v4();
    let source = fixture(root.path(), id, None).await;
    let mut value = pending(id, None, Some(base.path().to_owned()), false);
    value.live_prepare = true;
    save(root.path(), &value).unwrap();
    prepare(root.path(), &mut value).await.unwrap();
    value.live_prepare = false;
    save(root.path(), &value).unwrap();
    commit(root.path(), &mut value).await.unwrap();
    assert!(source.exists());
    // Simulate process restart immediately after authoritative pointer commit.
    run_pending(root.path()).await;
    assert!(source.exists());
    assert_eq!(
        assert_profile(root.path(), &value).await,
        destination(root.path(), &value)
    );
    cleanup_committed(root.path());
    assert!(!source.exists());
    assert!(!read_move(root.path(), id).unwrap().unwrap().cleanup_pending);
}

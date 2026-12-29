use super::*;

#[test]
fn managed_path_uses_only_supported_extensions() {
    let directory = tempfile::tempdir().unwrap();
    for extension in ["m4a", "mp3", "flac", "wav", "aac", "ogg", "opus"] {
        let relative = format!("Artist/Album/Track.{extension}");
        let path = asset_path(directory.path(), extension, &relative).unwrap();
        assert_eq!(
            path,
            directory
                .path()
                .join("Artist")
                .join("Album")
                .join(format!("Track.{extension}"))
        );
    }
    assert!(asset_path(directory.path(), "../mp3", "Artist/Album/Track.mp3").is_err());
    assert!(asset_path(directory.path(), "mp3", "flat.mp3").is_err());
}

#[test]
fn hashes_audio_larger_than_the_old_limit() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track.flac");
    let size = 41 * 1024 * 1024;
    File::create(&path).unwrap().set_len(size).unwrap();
    assert_eq!(digest(&path).unwrap().0, size as i64);
}

#[test]
fn detects_changed_and_empty_files() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("track.m4a");
    fs::write(&path, b"first").unwrap();
    let first = digest(&path).unwrap();
    fs::write(&path, b"other").unwrap();
    assert_ne!(digest(&path).unwrap(), first);
    fs::write(&path, b"").unwrap();
    assert!(digest(&path).is_err());
}

async fn audio_fixture() -> (tempfile::TempDir, crate::auth::AuthClient, PathBuf, PathBuf) {
    use crate::auth::{
        offline::tests::signed_grant, AuthClient, OfflineAccess, Role, Session, Status, User,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    use zeroize::Zeroizing;

    let directory = tempfile::tempdir().unwrap();
    let auth = AuthClient::new(directory.path().join("client")).unwrap();
    let user = User {
        id: Uuid::new_v4(),
        username: "quality-fixture".into(),
        role: Role::User,
        status: Status::Active,
        version: 1,
    };
    let device = Uuid::new_v4();
    let now = UNIX_EPOCH.elapsed().unwrap().as_secs();
    let grant = signed_grant(user.id, device, now, now + 600, 1);
    let offline = OfflineAccess::from_reply(None, Some(grant), user.id, device);
    *auth.lock_session().await = Some(Session::fixture(
        "http://127.0.0.1:8787/".parse().unwrap(),
        device,
        Zeroizing::new(String::new()),
        Zeroizing::new(String::new()),
        user,
        offline,
    ));
    let source = directory.path().join("fixture.mp3");
    let fixture = include_str!(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../../packages/native-music/tests/fixtures/audio-quality/320.mp3.b64"
    ));
    fs::write(&source, STANDARD.decode(fixture.trim()).unwrap()).unwrap();

    let flac = directory.path().join("fixture.flac");
    fs::write(
        &flac,
        STANDARD
            .decode(
                include_str!(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../../../packages/native-music/tests/fixtures/audio-quality/silence.flac.b64"
                ))
                .trim(),
            )
            .unwrap(),
    )
    .unwrap();
    (directory, auth, source, flac)
}

#[tokio::test]
async fn imported_flac_replaces_only_the_original_asset_and_sync_does_not_echo() {
    use meowwave_native_music::audio_provenance::Delivery;
    let (directory, auth, source, flac) = audio_fixture().await;
    let mut profile = LocalAudioProfile::open(&auth, None).await.unwrap();
    let metadata = layout::Metadata::default();
    for shared in [false, true] {
        let id = Uuid::new_v4();
        let old = profile
            .commit_managed(
                id,
                "Song".into(),
                &source,
                280,
                &metadata,
                CommitOrigin::default(),
            )
            .await
            .unwrap();
        assert_eq!(
            profile.next_non_flac("").await.unwrap(),
            Some((id.to_string(), old.asset_id.clone()))
        );
        let origin = || CommitOrigin {
            upgrade: Some(QualityUpgrade::imported_flac(id, old.asset_id.clone())),
            ..if shared {
                CommitOrigin::new(
                    AudioProvenance::new(Delivery::Storage, None).with_local_file(true, None),
                )
            } else {
                CommitOrigin::default()
            }
        };
        let fake = directory.path().join("fake.flac");
        fs::copy(&source, &fake).unwrap();
        assert!(profile
            .commit_managed(id, "Song".into(), &fake, 280, &metadata, origin())
            .await
            .is_err());
        assert_eq!(
            profile
                .verified_managed(id)
                .await
                .unwrap()
                .unwrap()
                .0
                .asset_id,
            old.asset_id
        );
        let saved = profile
            .commit_managed(id, "Song".into(), &flac, 280, &metadata, origin())
            .await
            .unwrap();
        assert_eq!(saved.sha256, digest(&flac).unwrap().1);
        assert!(profile.next_non_flac("").await.unwrap().is_none());
        assert!(matches!(
            profile
                .commit_managed(id, "Song".into(), &flac, 280, &metadata, origin())
                .await,
            Err(AudioError::DownloadCanceled)
        ));
        assert_eq!(
            profile
                .verified_managed(id)
                .await
                .unwrap()
                .unwrap()
                .0
                .asset_id,
            saved.asset_id
        );
    }
    let id = Uuid::new_v4();
    let remote = || CommitOrigin {
        replace_shared: true,
        ..CommitOrigin::default()
    };
    profile
        .commit_managed(id, "Remote".into(), &flac, 280, &metadata, remote())
        .await
        .unwrap();
    assert!(profile
        .commit_managed(id, "Remote".into(), &flac, 280, &metadata, remote())
        .await
        .is_err());
    let offers: Vec<String> = sqlx::query_scalar(
        "SELECT entity_id FROM outbox WHERE kind='storage_audio'
         AND json_extract(payload,'$.action')='quality_upgrade' ORDER BY local_seq",
    )
    .fetch_all(&mut profile.database)
    .await
    .unwrap();
    assert_eq!(offers.len(), 2);
    assert_eq!(offers[1], format!("{}/{id}", profile.device));
    assert!(source.exists() && flac.exists());
}

#[tokio::test]
async fn publishes_new_download_quality_from_real_file_without_preseeded_metadata() {
    use meowwave_native_music::audio_provenance::MeasuredAudio;
    let (directory, auth, source, flac) = audio_fixture().await;
    let mut profile = LocalAudioProfile::open(&auth, None).await.unwrap();
    let recording = Uuid::new_v4();
    let saved = profile
        .commit_managed(
            recording,
            "Fixture".into(),
            &source,
            280,
            &layout::Metadata::default(),
            CommitOrigin::default(),
        )
        .await
        .unwrap();
    let owner = profile
        .matching_audio(saved.size_bytes, &saved.sha256)
        .await
        .unwrap();
    assert!(profile
        .matching_audio(saved.size_bytes, &[0; 32])
        .await
        .is_none());
    assert!(reuse::linked_part(&owner, directory.path(), saved.size_bytes, &[0; 32]).is_none());
    let link =
        reuse::linked_part(&owner, directory.path(), saved.size_bytes, &saved.sha256).unwrap();
    assert_eq!(
        digest(link.path()).unwrap(),
        (saved.size_bytes, saved.sha256.clone())
    );
    drop(link);
    let origin = CommitOrigin {
        expected_bytes: Some((saved.size_bytes, saved.sha256.clone())),
        ..CommitOrigin::default()
    };
    let alias = Uuid::new_v4();
    profile
        .commit_managed(
            alias,
            "Other provider".into(),
            &source,
            280,
            &layout::Metadata::default(),
            origin,
        )
        .await
        .unwrap();
    let (_, alias_path) = profile.verified_managed(alias).await.unwrap().unwrap();
    assert_ne!(alias_path, owner);
    let unique: i64 = sqlx::query_scalar("SELECT coalesce(sum(size_bytes), 0) FROM (SELECT max(size_bytes) AS size_bytes FROM managed_audio GROUP BY sha256)")
        .fetch_one(&mut profile.database).await.unwrap();
    assert_eq!(unique, saved.size_bytes);
    let measured = saved.audio_quality.as_deref().unwrap();
    let audio: MeasuredAudio = serde_json::from_str(measured).unwrap();
    assert_eq!(audio.bitrate, Some(320_000));
    assert_eq!(audio.codec, "mp3");

    drop(profile);
    let inventory = inventory::read_priority(&auth, &[recording]).await.unwrap();
    let available = &inventory.registry.unwrap()[0].0;
    assert_eq!(available.asset_id, saved.asset_id);
    assert_eq!(available.audio_quality, saved.audio_quality);
    assert_eq!(available.provenance, saved.provenance);

    // An older manual VK asset had verified bytes but no measured properties.
    // Opening that individual asset repairs only its existing local quality field.
    use meowwave_native_music::audio_provenance::{AudioOrigin, Delivery};
    let mut profile = LocalAudioProfile::open(&auth, None).await.unwrap();
    let provenance = serde_json::to_string(&AudioProvenance::new(
        Delivery::Manual,
        AudioOrigin::manual_vk(-1, 7),
    ))
    .unwrap();
    sqlx::query("UPDATE managed_audio SET audio_quality=NULL, provenance=? WHERE recording_id=?")
        .bind(&provenance)
        .bind(recording.to_string())
        .execute(&mut profile.database)
        .await
        .unwrap();
    let before = inventory::revision(&mut profile.database).await.unwrap();
    let (repaired, _) = profile
        .verified_managed_for_playback(recording)
        .await
        .unwrap()
        .unwrap();
    assert_eq!(repaired.asset_id, saved.asset_id);
    assert_eq!(repaired.sha256, saved.sha256);
    assert_eq!(repaired.provenance.as_deref(), Some(provenance.as_str()));
    assert_eq!(repaired.audio_quality, saved.audio_quality);
    assert_ne!(
        inventory::revision(&mut profile.database).await.unwrap(),
        before
    );
    drop(profile);
    let inventory = inventory::read_priority(&auth, &[recording]).await.unwrap();
    let available = &inventory.registry.unwrap()[0].0;
    assert_eq!(available.audio_quality, repaired.audio_quality);

    // Replacing a verified MP3 with the same/worse bytes must keep the old
    // asset and avoid enqueueing Storage. Actual FLAC bytes commit together
    // with an exact-digest upgrade offer.
    let mut profile = LocalAudioProfile::open(&auth, None).await.unwrap();
    let (_, old_path) = profile.verified_managed(recording).await.unwrap().unwrap();
    let baseline = QualityUpgrade {
        recording,
        asset_id: repaired.asset_id.clone(),
        quality: Some(audio),
    };
    let make_origin = || CommitOrigin {
        upgrade: Some(baseline.clone()),
        ..CommitOrigin::default()
    };
    let same = profile
        .commit_managed(
            recording,
            "Fixture".into(),
            &source,
            280,
            &layout::Metadata::default(),
            make_origin(),
        )
        .await;
    assert!(matches!(same, Err(AudioError::DownloadNoBetterQuality)));
    assert!(old_path.is_file());
    assert_eq!(
        profile
            .verified_managed(recording)
            .await
            .unwrap()
            .unwrap()
            .0
            .asset_id,
        repaired.asset_id
    );
    let offers: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind='storage_audio' AND json_extract(payload,'$.action')='quality_upgrade'")
        .fetch_one(&mut profile.database).await.unwrap();
    assert_eq!(offers, 0);
    let replaced = profile
        .commit_managed(
            recording,
            "Fixture".into(),
            &flac,
            280,
            &layout::Metadata::default(),
            make_origin(),
        )
        .await
        .unwrap();
    assert_ne!(replaced.sha256, repaired.sha256);
    let (actual, new_path) = profile.verified_managed(recording).await.unwrap().unwrap();
    assert_eq!(actual.asset_id, replaced.asset_id);
    assert_eq!(fs::read(new_path).unwrap(), fs::read(&flac).unwrap());
    assert!(!old_path.exists());
    let digest: String = sqlx::query_scalar("SELECT json_extract(payload,'$.digest') FROM outbox WHERE kind='storage_audio' AND json_extract(payload,'$.action')='quality_upgrade'")
        .fetch_one(&mut profile.database).await.unwrap();
    assert_eq!(
        digest,
        replaced
            .sha256
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>()
    );

    // A centrally acquired better copy uses the same guarded replacement,
    // but does not offer already published bytes back to Storage.
    let recording = Uuid::new_v4();
    let old = profile
        .commit_managed(
            recording,
            "Shared fixture".into(),
            &source,
            280,
            &layout::Metadata::default(),
            CommitOrigin::default(),
        )
        .await
        .unwrap();
    let baseline = QualityUpgrade {
        recording,
        asset_id: old.asset_id,
        quality: baseline.quality.clone(),
    };
    let (_, old_path) = profile.verified_managed(recording).await.unwrap().unwrap();
    let origin = || CommitOrigin {
        upgrade: Some(baseline.clone()),
        ..CommitOrigin::new(AudioProvenance::new(Delivery::Storage, None))
    };
    assert!(matches!(
        profile
            .commit_managed(
                recording,
                "Shared fixture".into(),
                &source,
                280,
                &layout::Metadata::default(),
                origin(),
            )
            .await,
        Err(AudioError::DownloadNoBetterQuality)
    ));
    assert!(old_path.exists());
    let saved = profile
        .commit_managed(
            recording,
            "Shared fixture".into(),
            &flac,
            280,
            &layout::Metadata::default(),
            origin(),
        )
        .await
        .unwrap();
    assert_ne!(saved.sha256, old.sha256);
    let offers: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM outbox WHERE kind='storage_audio'
         AND json_extract(payload,'$.action')='quality_upgrade'",
    )
    .fetch_one(&mut profile.database)
    .await
    .unwrap();
    assert_eq!(offers, 1);
}

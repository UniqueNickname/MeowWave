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

#[tokio::test]
async fn publishes_new_download_quality_from_real_file_without_preseeded_metadata() {
    use crate::auth::{
        offline::tests::signed_grant, AuthClient, OfflineAccess, Role, Session, Status, User,
    };
    use base64::{engine::general_purpose::STANDARD, Engine};
    use meowwave_native_music::audio_provenance::MeasuredAudio;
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
}

use std::{fs, net::SocketAddr};

use meowwave_server::{
    auth::{auth_router, bootstrap_admin},
    open_database,
};

use super::*;
use crate::auth::ConnectInput;

#[tokio::test]
#[ignore = "requires the built Windows CLAP package and an MP3 fixture"]
async fn windows_worker_publishes_a_real_embedding_for_verified_local_audio() {
    let bundle = PathBuf::from(std::env::var_os("MEOWWAVE_CLAP_TEST_BUNDLE").unwrap());
    let audio =
        PathBuf::from(std::env::var_os("MEOWWAVE_CLAP_TEST_AUDIO").unwrap()).join("tone.mp3");
    let model: Value =
        serde_json::from_slice(&fs::read(bundle.join("model.json")).unwrap()).unwrap();
    let digest = model["artifact_digest"].as_str().unwrap();
    let model_id = model["id"].as_str().unwrap();
    let directory = tempfile::tempdir().unwrap();
    let database = open_database(&directory.path().join("server.sqlite"))
        .await
        .unwrap();
    let password = "Synthetic integration password";
    bootstrap_admin(&database, "Owner", password).await.unwrap();
    let router = auth_router(database.clone(), &directory.path().join("signing-key"))
        .await
        .unwrap();
    let enrollment = meowwave_server::auth::issue_desktop_enrollment(&database, "Owner")
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let server_url = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });

    let client = AuthClient::new(directory.path().join("client")).unwrap();
    let user = client
        .connect(ConnectInput {
            server_url,
            username: "Owner".into(),
            password: password.into(),
            invite: None,
            desktop_enrollment: Some(enrollment.to_string()),
        })
        .await
        .unwrap();
    let scope = Scope::read(&client).await.unwrap();
    let recording = Uuid::new_v4().to_string();
    let package = client.data_root.join("analysis").join(digest);
    fs::create_dir_all(&package).unwrap();
    for file in ["audio.onnx", "onnxruntime.dll", "meowwave-analyzer.exe"] {
        fs::copy(
            bundle.join("analysis").join(digest).join(file),
            package.join(file),
        )
        .unwrap();
    }

    sqlx::query("INSERT INTO recordings (id, title, sort_key, version_kind, added_at, revision) VALUES (?, 'Tone', 'tone', 'unknown', 0, 1)")
        .bind(&recording).execute(&database).await.unwrap();
    sqlx::query(
        "INSERT INTO embedding_models (id, name, version, dim, artifact_digest, license, manifest, status, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, 'allowed', 0, 0)",
    )
    .bind(model_id)
    .bind(model["name"].as_str().unwrap())
    .bind(model["version"].as_str().unwrap())
    .bind(model["dim"].as_i64().unwrap())
    .bind(digest)
    .bind(model["license"].as_str().unwrap())
    .bind(model["manifest"].to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO embedding_analysis_trusted_devices (user_id, device_id) VALUES (?, ?)",
    )
    .bind(user.id.to_string())
    .bind(scope.device.to_string())
    .execute(&database)
    .await
    .unwrap();
    sqlx::query("INSERT INTO device_availability VALUES (?, ?, ?, 'available', 1, 0)")
        .bind(user.id.to_string())
        .bind(scope.device.to_string())
        .bind(&recording)
        .execute(&database)
        .await
        .unwrap();

    let mut profile = LocalAudioProfile::open(&client, Some(&scope.path))
        .await
        .unwrap();
    let audio_root = profile.managed_directory().unwrap();
    let relative_path = "Test artist/Test album/tone.mp3";
    let file = audio_root.join(relative_path);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::copy(audio, &file).unwrap();
    let (size, sha) = super::super::managed::digest(&file).unwrap();
    sqlx::query(
        "INSERT INTO managed_audio (recording_id, asset_id, title, size_bytes, sha256, duration_ms, saved_at, extension, relative_path)
         VALUES (?, ?, 'Tone', ?, ?, 6000, 0, 'mp3', ?)",
    )
    .bind(&recording).bind(Uuid::new_v4().to_string()).bind(size).bind(&sha).bind(relative_path)
    .execute(&mut profile.database).await.unwrap();
    drop(profile);

    tokio::time::timeout(
        Duration::from_secs(60),
        analyze_next(&client, &mut ModelProbe::default()),
    )
    .await
    .unwrap()
    .unwrap();
    let activity = activity::read(&client).await.unwrap();
    assert_eq!(activity.phase, "complete");
    assert_eq!(
        (activity.total, activity.complete, activity.retry),
        (1, 1, 0)
    );
    assert!(activity.model_known);
    assert_eq!(activity.timing_samples, 1);
    assert!(activity.average_analysis_ms.is_some_and(|ms| ms > 0));
    assert_eq!(activity.estimated_remaining_ms, Some(0));
    assert_eq!(activity.tracks.len(), 1);
    assert_eq!(activity.tracks[0].phase, "complete");
    let (dim, trust, bytes): (i64, i64, Vec<u8>) = sqlx::query_as(
        "SELECT dim, trust, vector FROM embeddings WHERE recording_id = ? AND model_id = ?",
    )
    .bind(&recording)
    .bind(model_id)
    .fetch_one(&database)
    .await
    .unwrap();
    assert_eq!((dim, trust), (512, 1));
    assert_eq!(bytes.len(), 512 * 4);
    let norm: f32 = bytes
        .as_chunks::<4>()
        .0
        .iter()
        .map(|part| {
            let value = f32::from_le_bytes(*part);
            value * value
        })
        .sum();
    assert!((norm - 1.0).abs() < 0.00001);
    assert_eq!(
        super::super::managed::digest(&file).unwrap(),
        (size, sha.clone())
    );
    let mut profile = LocalAudioProfile::open(&client, Some(&scope.path))
        .await
        .unwrap();
    let completed: bool = sqlx::query_scalar("SELECT complete FROM local_embedding_analysis")
        .fetch_one(&mut profile.database)
        .await
        .unwrap();
    assert!(completed);
    drop(profile);

    // Reuse the installed model for three distinct recordings with two rolling slots.
    settings::write(&client, 2).await.unwrap();
    let mut profile = LocalAudioProfile::open(&client, Some(&scope.path))
        .await
        .unwrap();
    let mut additional = Vec::new();
    for index in 0..3 {
        let recording = Uuid::new_v4().to_string();
        let relative = format!("Test artist/Test album/tone-{index}.mp3");
        fs::copy(&file, audio_root.join(&relative)).unwrap();
        sqlx::query("INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision) VALUES (?,'Tone','tone','unknown',0,1)")
            .bind(&recording).execute(&database).await.unwrap();
        sqlx::query("INSERT INTO device_availability VALUES (?, ?, ?, 'available', 1, 0)")
            .bind(user.id.to_string())
            .bind(scope.device.to_string())
            .bind(&recording)
            .execute(&database)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO managed_audio (recording_id,asset_id,title,size_bytes,sha256,duration_ms,saved_at,extension,relative_path)
             VALUES (?,?,'Tone',?,?,6000,0,'mp3',?)",
        )
        .bind(&recording)
        .bind(Uuid::new_v4().to_string())
        .bind(size)
        .bind(&sha)
        .bind(relative)
        .execute(&mut profile.database)
        .await
        .unwrap();
        additional.push(recording);
    }
    drop(profile);
    tokio::time::timeout(
        Duration::from_secs(120),
        analyze_next(&client, &mut ModelProbe::default()),
    )
    .await
    .unwrap()
    .unwrap();
    let activity = activity::read(&client).await.unwrap();
    assert_eq!(activity.parallelism, 2);
    assert_eq!((activity.total, activity.complete), (4, 4));
    assert_eq!(activity.timing_samples, 3);
    assert_eq!(activity.estimated_remaining_ms, Some(0));
    for recording in additional {
        let trusted: i64 = sqlx::query_scalar("SELECT trust FROM embeddings WHERE recording_id=?")
            .bind(recording)
            .fetch_one(&database)
            .await
            .unwrap();
        assert_eq!(trusted, 1);
    }
    server.abort();
}

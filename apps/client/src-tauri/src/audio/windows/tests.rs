use std::{
    os::windows::ffi::OsStrExt,
    thread,
    time::{Duration, Instant},
};

use super::*;

#[test]
fn stopping_invalidates_a_file_picker_completion() {
    let mut engine = Engine::new();
    engine
        .handle(Request::Control(Action::Stop { media_from: None }))
        .unwrap();
    let opened = engine
        .handle(Request::Open {
            path: vec![],
            generation: 0,
            target: None,
        })
        .unwrap();
    assert!(opened.is_none());
    let state = engine.snapshot().unwrap();
    assert_eq!(state.state, PlaybackState::Idle);
    assert!(state.title.is_none());
}

#[test]
fn a_new_selection_invalidates_an_older_external_open() {
    tauri::async_runtime::block_on(async {
        let service = AudioService::new().unwrap();
        let first = service
            .control(Action::Stop { media_from: None })
            .await
            .unwrap();
        let second = service
            .control(Action::Stop { media_from: None })
            .await
            .unwrap();
        let directory = tempfile::tempdir().unwrap();
        let result = service
            .request(Request::OpenExternal {
                audio: Arc::new(crate::music::PreparedAudio {
                    path: directory.path().join("not-opened.mp3"),
                    directory,
                    expected_duration_ms: None,
                }),
                title: "Superseded".into(),
                generation: first.generation,
                target: None,
            })
            .await
            .unwrap();
        assert!(result.is_none());
        assert_eq!(*service.playback_generation().borrow(), second.generation);
    });
}

#[test]
fn ending_a_session_invalidates_in_flight_opens() {
    tauri::async_runtime::block_on(async {
        let service = AudioService::new().unwrap();
        let generation = *service.playback_generation().borrow();
        service.end_session().await;
        let stale = service
            .request(Request::Open {
                path: vec![],
                generation,
                target: None,
            })
            .await
            .unwrap();
        assert!(stale.is_none());
        assert!(*service.playback_generation().borrow() > generation);
    });
}

#[test]
fn missing_linked_file_is_reported_by_the_native_engine() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("missing.wav");
        let audio = AudioService::new().unwrap();
        let result = audio
            .request(Request::Open {
                path: path.as_os_str().encode_wide().collect(),
                generation: 0,
                target: None,
            })
            .await;
        assert!(matches!(result, Err(AudioError::FileMissing)));
    });
}

#[test]
#[ignore = "requires an interactive Windows audio endpoint"]
fn winrt_plays_pauses_and_seeks_a_local_wav() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("тестовый.wav");
        let frame_count = 40_000u32;
        let data_size = frame_count * 2;
        let mut wav = b"RIFF".to_vec();
        wav.extend_from_slice(&(36 + data_size).to_le_bytes());
        wav.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        wav.extend_from_slice(&8000u32.to_le_bytes());
        wav.extend_from_slice(&16000u32.to_le_bytes());
        wav.extend_from_slice(b"\x02\0\x10\0data");
        wav.extend_from_slice(&data_size.to_le_bytes());
        wav.resize(wav.len() + data_size as usize, 0);
        std::fs::write(&file, wav).unwrap();

        let audio = AudioService::new().unwrap();
        audio.control(Action::Volume { value: 0.0 }).await.unwrap();
        let target = Target {
            path: directory.path().join("profile.sqlite"),
            device: Uuid::new_v4(),
            recording: Uuid::new_v4(),
            source: None,
            context: ListeningContext::Track,
        };
        let mut database = crate::library::profile_db::open_database(&target.path)
            .await
            .unwrap();
        let opened = audio
            .request(Request::Open {
                path: file.as_os_str().encode_wide().collect(),
                generation: 0,
                target: Some(target.clone()),
            })
            .await
            .unwrap()
            .unwrap();
        assert_eq!(opened.title.as_deref(), Some("тестовый.wav"));
        assert_ne!(opened.state, PlaybackState::Playing);
        audio.control(Action::Play).await.unwrap();
        let deadline = Instant::now() + Duration::from_secs(8);
        loop {
            let state = audio
                .control(Action::Snapshot { media_ack: None })
                .await
                .unwrap();
            assert!(state.error.is_none(), "{state:?}");
            if state.state == PlaybackState::Playing && state.position_ms > 100 {
                assert_eq!(state.duration_ms, Some(5000));
                break;
            }
            assert!(Instant::now() < deadline, "{state:?}");
            thread::sleep(Duration::from_millis(40));
        }
        audio.control(Action::Pause).await.unwrap();
        audio
            .control(Action::Seek { position_ms: 2000 })
            .await
            .unwrap();
        let deadline = Instant::now() + Duration::from_secs(4);
        loop {
            let state = audio
                .control(Action::Snapshot { media_ack: None })
                .await
                .unwrap();
            if state.state == PlaybackState::Paused && (1900..=2100).contains(&state.position_ms) {
                assert_eq!(state.volume, 0.0);
                break;
            }
            assert!(Instant::now() < deadline, "{state:?}");
            thread::sleep(Duration::from_millis(40));
        }
        assert_eq!(
            audio
                .control(Action::Stop { media_from: None })
                .await
                .unwrap()
                .state,
            PlaybackState::Idle
        );
        let (kind, played_ms, recording): (String, i64, String) = sqlx::query_as(
            "SELECT json_extract(payload, '$.kind'), json_extract(payload, '$.played_ms'),
                    json_extract(payload, '$.recording_id') FROM playback_journal ORDER BY seq DESC LIMIT 1",
        ).fetch_one(&mut database).await.unwrap();
        assert_eq!(kind, "interrupted");
        assert_eq!(recording, target.recording.to_string());
        assert!((1..2000).contains(&played_ms));
    });
}

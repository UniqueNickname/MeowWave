use super::*;

#[test]
fn classifies_stderr_without_disclosing_urls() {
    assert_eq!(
        stderr_category(b"ERROR: HTTP Error 403: https://example.test/?token=secret"),
        "HTTP 403 (access forbidden)"
    );
    assert_eq!(
        stderr_category(b"Sign in to confirm"),
        "authentication required"
    );
    assert_eq!(
        stderr_category(b"secret"),
        "extractor failed (unclassified)"
    );
}

#[test]
fn accepts_one_complete_supported_audio_file_only() {
    let directory = tempfile::tempdir().unwrap();
    let mp3 = directory.path().join("audio.mp3");
    std::fs::write(&mp3, b"fixture").unwrap();
    assert_eq!(downloaded_path(directory.path(), 8).unwrap(), mp3);
    assert!(downloaded_path(directory.path(), 3).is_err());
    let m4a = directory.path().join("audio.m4a");
    std::fs::write(&m4a, b"fixture").unwrap();
    assert!(downloaded_path(directory.path(), 8).is_err());
    std::fs::remove_file(mp3).unwrap();
    assert_eq!(downloaded_path(directory.path(), 8).unwrap(), m4a);
}

#[test]
fn accepts_audio_larger_than_the_old_limit() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("audio.mp3");
    std::fs::File::create(&path)
        .unwrap()
        .set_len(41 * 1024 * 1024)
        .unwrap();
    assert_eq!(
        downloaded_path(directory.path(), i64::MAX as u64).unwrap(),
        path
    );
}

#[test]
fn music_search_is_song_filtered_and_query_cannot_change_the_url() {
    let query = "песня & #songs?x=1";
    let target = search_target(MusicSearchProvider::YoutubeMusic, query, RESULT_LIMIT).unwrap();
    let url = reqwest::Url::parse(&target).unwrap();
    assert_eq!(url.host_str(), Some("music.youtube.com"));
    assert_eq!(url.path(), "/search");
    assert_eq!(url.fragment(), Some("songs"));
    assert_eq!(url.query_pairs().count(), 1);
    assert_eq!(url.query_pairs().next().unwrap().1, query);
    assert_eq!(
        search_target(MusicSearchProvider::Youtube, query, RESULT_LIMIT).unwrap(),
        format!("ytsearch10:{query}")
    );
}

#[test]
fn search_results_are_bounded_and_keep_provider_ids() {
    let bytes = br#"{"entries":[
        null,
        {"id":"abcdefghijk","title":"A track","channel":"Artist","duration":180.5},
        {"id":"abcdefghijk","title":"Duplicate","duration":180},
        {"id":"bad/../../x","title":"Invalid","duration":180},
        {"id":"ABCDEFGHIJK","title":"Live","duration":30,"live_status":"is_live"},
        {"id":"0123456789A","title":"Too long","duration":1201},
        {"id":"0123456789B","title":"Other","uploader":"Uploader","duration":60}
    ]}"#;
    let results = parse_results(MusicProvider::Youtube, bytes).unwrap();
    assert_eq!(results.len(), 2);
    assert_eq!(results[0].external_id, "abcdefghijk");
    assert_eq!(results[0].duration_ms, Some(180_500));
    assert_eq!(results[1].channel.as_deref(), Some("Uploader"));
    assert!(!MusicProvider::Youtube.valid_id("--help"));
    assert!(!MusicProvider::Youtube.valid_id("https://x.y"));
}

#[test]
fn soundcloud_search_preserves_numeric_track_identity() {
    let target =
        search_target(MusicSearchProvider::Soundcloud, "Artist Song", RESULT_LIMIT).unwrap();
    assert_eq!(target, "scsearch10:Artist Song");
    let bytes = br#"{"entries":[
        {"id":"12345678901","title":"Song","uploader":"Artist","duration":180.5},
        {"id":"soundcloud:tracks:12345678901","title":"Duplicate","duration":180},
        {"id":"0123","title":"Invalid","duration":180},
        {"id":"https://example.test","title":"Invalid","duration":180}
    ]}"#;
    let tracks = parse_results(MusicProvider::Soundcloud, bytes).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].provider, MusicProvider::Soundcloud);
    assert_eq!(tracks[0].external_id, "12345678901");
    assert_eq!(tracks[0].duration_ms, Some(180_500));
    assert!(!MusicProvider::Soundcloud.valid_id("12a"));
}

#[test]
fn preserves_music_metadata_and_channel_separately() {
    let bytes = br#"{"entries":[
        {"id":"abcdefghijk","title":"Video name","track":"Song","artist":"Artist",
         "channel":"Record label","duration":180},
        {"id":"ABCDEFGHIJK","title":"Song","channel":"Artist"}
    ]}"#;
    let tracks = parse_results(MusicProvider::Youtube, bytes).unwrap();
    assert_eq!(tracks[0].title, "Song");
    assert_eq!(tracks[0].channel.as_deref(), Some("Record label"));
    assert_eq!(tracks[0].artists, ["Artist"]);
    assert_eq!(
        metadata::incomplete_video_ids(bytes, "Artist Song", true, &[]),
        ["ABCDEFGHIJK"]
    );
}

#[test]
fn malformed_provider_response_is_not_an_empty_success() {
    assert!(matches!(
        parse_results(MusicProvider::Youtube, b"not json"),
        Err(MusicError::ProviderFailed)
    ));
}

#[test]
fn only_an_actual_missing_extractor_is_reported_as_missing() {
    let folder = tempfile::tempdir().unwrap();
    let mut command = Command::new(folder.path().join("missing-yt-dlp"));
    assert_eq!(
        run(&mut command, Duration::from_secs(1), || true),
        Err(MusicError::YtDlpMissing),
    );
    assert_eq!(
        audio_target(MusicProvider::Bandcamp, "42:artist/song"),
        Err(MusicError::ProviderUnavailable),
    );
}

use super::*;

fn metadata_candidate(host: &str, duration: Option<u64>) -> Candidate {
    Candidate {
        track: ExternalTrack {
            provider: MusicProvider::Flacora,
            external_id: "a".repeat(64),
            title: "Synthetic Song".into(),
            channel: None,
            artists: vec!["Synthetic Artist".into()],
            duration_ms: duration,
        },
        urls: vec![track_url(&format!("https://{host}/track/42")).unwrap()],
        quality: 2,
        isrc: Some("ZZAAA2600001".into()),
    }
}

#[test]
fn missing_qobuz_duration_requires_independent_matching_isrc_metadata() {
    let qobuz = metadata_candidate("qobuz.com", None);
    let deezer = metadata_candidate("deezer.com", Some(180_000));
    let tidal = metadata_candidate("tidal.com", Some(181_000));
    assert_eq!(
        metadata::corroborated_qobuz_duration(&qobuz, &[deezer.clone(), tidal.clone()]),
        Ok(180_000)
    );
    let mut wrong = tidal.clone();
    wrong.track.duration_ms = Some(190_000);
    assert!(metadata::corroborated_qobuz_duration(&qobuz, &[deezer.clone(), wrong]).is_err());
    let mut wrong = deezer.clone();
    wrong.track.title = "Synthetic Song (Live)".into();
    assert!(metadata::corroborated_qobuz_duration(&qobuz, &[wrong]).is_err());
    let mut wrong = deezer.clone();
    wrong.track.artists = vec!["Wrong Artist".into()];
    assert!(metadata::corroborated_qobuz_duration(&qobuz, &[wrong]).is_err());
    let mut wrong = deezer.clone();
    wrong.isrc = Some("ZZAAA2600002".into());
    assert!(metadata::corroborated_qobuz_duration(&qobuz, &[wrong]).is_err());
    let same_service = metadata_candidate("qobuz.com", Some(180_000));
    assert!(metadata::corroborated_qobuz_duration(&qobuz, &[same_service]).is_err());
    assert!(metadata::conflicting_isrc(
        &json!({"isrc":"ZZAAA2600001"}),
        &[json!({"event":"recording","isrc":"ZZAAA2600002"})]
    ));
    assert!(!metadata::conflicting_isrc(
        &json!({"isrc":"ZZAAA2600001"}),
        &[json!({"event":"recording","isrc":"ZZAAA2600001"})]
    ));
    let mut no_id = qobuz;
    no_id.isrc = None;
    assert!(metadata::corroborated_qobuz_duration(&no_id, &[deezer]).is_err());
}

#[cfg(unix)]
#[test]
fn qobuz_search_hydrates_duration_from_local_catalog_fixture_without_acquiring_audio() {
    let root = tempfile::tempdir().unwrap();
    fake(root.path(), "catalog", "metadata", true);
    fake(root.path(), "downloader", "downloader", false);
    for id in ["catalog", "downloader"] {
        let path = root
            .path()
            .join("extensions")
            .join(id)
            .join("extension.json");
        let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
        m["hosts"] = json!(["deezer.com", "qobuz.com"]);
        std::fs::write(path, m.to_string()).unwrap();
    }
    let config = Config::load(root.path().into(), "catalog,downloader").unwrap();
    install_script(
        &config.catalog[0].program,
        r#"#!/bin/sh
printf '%s\n' '@flacora {"event":"catalog","page":{"items":[{"kind":"track","title":"Synthetic Song","detail":"Synthetic Artist","url":"https://qobuz.com/track/42","isrc":"ZZAAA2600001"},{"kind":"track","title":"Synthetic Song","detail":"Synthetic Artist","url":"https://qobuz.com/track/43"},{"kind":"track","title":"Synthetic Song","detail":"Synthetic Artist","url":"https://deezer.com/track/44","duration_ms":180000,"isrc":"ZZAAA2600001"}]}}'
"#,
    );
    let trace = crate::search_trace::SearchTrace::for_test(root.path());
    let tracks = crate::search_trace::scoped(Some(&trace), || {
        search_with(
            &config,
            "Synthetic Artist Synthetic Song",
            &["Synthetic Song".into()],
            &|| true,
            |_, _| None,
        )
    })
    .unwrap();
    let log = std::fs::read_to_string(
        root.path()
            .join("Synthetic Song — Synthetic Artist — 2000ms.log"),
    )
    .unwrap();
    let fields = log
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .filter(|row| row["stage"] == "flacora_qobuz_catalog_fields")
        .collect::<Vec<_>>();
    assert_eq!(fields.len(), 2);
    assert_eq!(
        fields[0]["details"]["fields"]["recording_fields"]["duration_ms"],
        "missing"
    );
    assert_eq!(fields[0]["details"]["fields"]["isrc_valid"], true);
    assert_eq!(fields[1]["details"]["fields"]["isrc_valid"], false);
    assert!(!log.contains("https://"));
    assert!(!log.contains("ZZAAA2600001"));
    assert_eq!(tracks.len(), 2);
    assert!(tracks
        .iter()
        .all(|track| track.duration_ms == Some(180_000)));
    assert_eq!(
        tracks
            .iter()
            .filter_map(|t| candidate(&t.external_id))
            .filter(|c| manifest::service_name(&c.urls[0]) == Some("Qobuz"))
            .count(),
        1
    );
}

#[test]
fn qobuz_web_defers_duration_without_isrc() {
    let dir = tempfile::tempdir().unwrap();
    fake(dir.path(), "catalog", "metadata", true);
    fake(dir.path(), "qobuz-web", "downloader", false);
    let config = Config::load(dir.path().into(), "catalog,qobuz-web").unwrap();
    let item = json!({"kind":"track","title":"Song","detail":"Artist","url":"https://qobuz.com/track/71234"});
    let url = track_url(item["url"].as_str().unwrap()).unwrap();
    let c = qobuz_web_candidate(&item, &url, &config, dir.path()).unwrap();
    assert!(c.isrc.is_none());
    assert!(c.track.duration_ms.is_none());
    let tracks = cache_candidates(vec![c]);
    let plan =
        crate::source_resolution::storage_search_plan("Artist", "Song", 180000, &[]).unwrap();
    assert!(plan.matches(&tracks[0]));
    let wrong = crate::source_resolution::storage_search_plan("Artist", "Song (Live)", 180000, &[])
        .unwrap();
    assert!(!wrong.matches(&tracks[0]));
}

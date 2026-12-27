use super::*;
use base64::{engine::general_purpose::STANDARD, Engine};
use serde_json::json;

fn fake(root: &Path, id: &str, kind: &str, catalog: bool) {
    let dir = root.join("extensions").join(id);
    std::fs::create_dir_all(&dir).unwrap();
    let executables = json!({
        "windows-x64": "bin/windows-x64/stub.exe",
        "windows-arm64": "bin/windows-arm64/stub.exe",
        "linux-x64": "bin/linux-x64/stub",
        "linux-arm64": "bin/linux-arm64/stub",
        "macos-x64": "bin/macos-x64/stub",
        "macos-arm64": "bin/macos-arm64/stub"
    });
    for exe in executables.as_object().unwrap().values() {
        let path = dir.join(exe.as_str().unwrap());
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, b"fixture").unwrap();
    }
    let manifest = json!({"id":id,"package_format":3,"kind":kind,"catalog":catalog,"hosts":["deezer.com","tidal.com","qobuz.com"],"executable":executables,"args":if kind=="downloader"{vec!["{url}","--output","{output}"]}else{vec!["{url}"]},"options":if kind=="downloader"{json!([{"choices":[{"value":"cd","audio_quality":"cd"},{"value":"hires","audio_quality":"hires"},{"value":"best","audio_quality":"best"}],"args":["--quality","{value}"],"default":"cd"}])}else{json!([])}});
    std::fs::write(dir.join("extension.json"), manifest.to_string()).unwrap();
}
#[cfg(unix)]
fn install_script(program: &Path, script: &str) {
    use std::{os::unix::fs::PermissionsExt, process::Command};

    // Write a new inode in a child, not in the parallel test process. A
    // concurrently forked child can otherwise inherit the writable
    // descriptor despite CLOEXEC and a subsequent exec can hit ETXTBSY
    // (https://github.com/rust-lang/rust/issues/114554).
    let staging = program.with_extension("script-tmp");
    let write = r#"printf '%s' "$1" > "$2""#;
    let status = Command::new("/bin/sh")
        .args(["-c", write, "write-fixture", script])
        .arg(&staging)
        .status()
        .unwrap();
    assert!(status.success());
    std::fs::set_permissions(&staging, std::fs::Permissions::from_mode(0o700)).unwrap();
    std::fs::rename(staging, program).unwrap();
}

#[test]
fn extension_contract_is_explicit_and_quality_is_maximum() {
    let dir = tempfile::tempdir().unwrap();
    fake(dir.path(), "catalog", "metadata", true);
    fake(dir.path(), "resolver", "resolver", false);
    fake(dir.path(), "downloader", "downloader", false);
    let config = Config::load(dir.path().into(), "catalog,resolver,downloader").unwrap();
    let url = track_url("https://www.deezer.com/track/42").unwrap();
    assert_eq!(
        config.downloaders[0]
            .download_args(&url, dir.path())
            .unwrap()
            .0,
        3
    );
    assert_eq!(
        config.downloaders[0]
            .download_args(&url, dir.path())
            .unwrap()
            .1
            .last()
            .unwrap(),
        "best"
    );
    assert!(Config::load(dir.path().into(), "catalog,../evil").is_err());
    let spotify = track_url("https://open.spotify.com/track/abc123").unwrap();
    assert!(config.downloaders[0]
        .download_args(&spotify, dir.path())
        .is_none());
    for url in [
        "http://deezer.com/track/42",
        "https://deezer.com.evil.test/track/42",
        "https://127.0.0.1/track/42",
        "https://tidal.com/browse/album/2",
        "https://someone@tidal.com/track/2",
    ] {
        assert!(track_url(url).is_none());
    }
}
#[test]
fn rejects_unsafe_nested_executable_paths() {
    let dir = tempfile::tempdir().unwrap();
    fake(dir.path(), "catalog", "metadata", true);
    fake(dir.path(), "downloader", "downloader", false);
    let manifest = dir.path().join("extensions/downloader/extension.json");
    let original: Value = serde_json::from_slice(&std::fs::read(&manifest).unwrap()).unwrap();
    for bad in [
        "/bin/stub.exe",
        "bin/../stub.exe",
        "bin//stub.exe",
        "C:/bin/stub.exe",
        "bin\\stub.exe",
        "bin/stub.exe:stream",
    ] {
        let mut invalid = original.clone();
        for value in invalid["executable"].as_object_mut().unwrap().values_mut() {
            *value = json!(bad);
        }
        std::fs::write(&manifest, invalid.to_string()).unwrap();
        assert!(Config::load(dir.path().into(), "catalog,downloader").is_err());
    }
    // These variants would resolve to the existing fixture binary. Reject
    // them lexically, not merely because the target file is missing.
    for prefix in ["bin/./", "bin/../bin/", "bin//"] {
        let mut invalid = original.clone();
        for value in invalid["executable"].as_object_mut().unwrap().values_mut() {
            *value = json!(value.as_str().unwrap().replacen("bin/", prefix, 1));
        }
        std::fs::write(&manifest, invalid.to_string()).unwrap();
        assert!(Config::load(dir.path().into(), "catalog,downloader").is_err());
    }
    std::fs::write(manifest, original.to_string()).unwrap();
    assert!(Config::load(dir.path().into(), "catalog,downloader").is_ok());
}

#[test]
fn catalog_and_resolver_require_duration_and_identity_and_produce_opaque_id() {
    let dir = tempfile::tempdir().unwrap();
    fake(dir.path(), "catalog", "metadata", true);
    fake(dir.path(), "downloader", "downloader", false);
    let config = Config::load(dir.path().into(), "catalog,downloader").unwrap();
    let item = json!({"kind":"track","title":"Song","detail":"Artist","url":"https://deezer.com/track/42"});
    assert!(build_candidate(&item, &[], &config, dir.path()).is_none());
    let evidence = vec![
        json!({"event":"recording","duration_ms":2000}),
        json!({"event":"track","artist":"Artist","title":"Song"}),
        json!({"event":"links","links":{"Tidal":"https://tidal.com/track/99","Bad":"https://localhost/track/5"}}),
    ];
    let c = build_candidate(&item, &evidence, &config, dir.path()).unwrap();
    assert_eq!(c.urls.len(), 2);
    assert!(valid_id(&c.track.external_id));
    assert_eq!(c.track.duration_ms, Some(2000));
    assert_eq!(c.quality, 3);
    assert!(build_candidate(
        &item,
        &[json!({"event":"recording","duration_ms":2000,"ambiguous":true})],
        &config,
        dir.path()
    )
    .is_none());
    let mut wrong = evidence;
    wrong[1]["title"] = json!("Another Song");
    assert!(build_candidate(&item, &wrong, &config, dir.path()).is_none());
}
#[test]
fn accepts_only_verified_tagged_flac_inside_private_output() {
    let root = tempfile::tempdir().unwrap();
    let out = root.path().join("out");
    std::fs::create_dir(&out).unwrap();
    let path = out.join("audio.flac");
    std::fs::write(
        &path,
        STANDARD
            .decode(
                include_str!("../../tests/fixtures/audio-quality/flacora-tagged.flac.b64").trim(),
            )
            .unwrap(),
    )
    .unwrap();
    let c = Candidate {
        track: ExternalTrack {
            provider: MusicProvider::Flacora,
            external_id: "a".repeat(64),
            title: "Song".into(),
            artists: vec!["Artist".into()],
            channel: None,
            duration_ms: Some(2000),
        },
        urls: vec![],
        quality: 3,
        isrc: None,
    };
    let events = vec![json!({"event":"saved","path":path.to_str().unwrap()})];
    let selected = selected_file(&out, &events).unwrap();
    verify(&selected, &c).unwrap();
    let mut deferred = c.clone();
    deferred.track.duration_ms = None;
    verify(&selected, &deferred).unwrap();
    deferred.track.title = "Wrong recording".into();
    assert!(verify(&selected, &deferred).is_err());
    assert_eq!(selected, path);
    #[cfg(windows)]
    assert!(matches!(selected.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_))));
    // The executable may report a canonical/extended path or a relative
    // path. Both must return the trusted output directory's path spelling.
    let canonical = path.canonicalize().unwrap();
    for saved in [canonical.to_str().unwrap(), "audio.flac"] {
        assert_eq!(
            selected_file(&out, &[json!({"event":"saved","path":saved})]).unwrap(),
            path
        );
    }
    let mut bad = c.clone();
    bad.track.title = "A different song".into();
    assert!(verify(&selected, &bad).is_err());
    let outside = root.path().join("outside.flac");
    std::fs::copy(&path, &outside).unwrap();
    assert!(selected_file(
        &out,
        &[json!({"event":"saved","path":outside.to_str().unwrap()})]
    )
    .is_err());
    std::fs::write(&path, b"fLaC not audio").unwrap();
    assert!(verify(&path, &c).is_err());
}

#[cfg(unix)]
#[test]
fn actual_cli_search_resolve_and_download_accepts_only_its_verified_file() {
    let root = tempfile::tempdir().unwrap();
    fake(root.path(), "catalog", "metadata", true);
    fake(root.path(), "resolver", "resolver", false);
    fake(root.path(), "downloader", "downloader", false);
    let install = |id: &str, script: &str| {
        let config = Config::load(root.path().into(), "catalog,resolver,downloader").unwrap();
        let ext = match id {
            "catalog" => &config.catalog[0],
            "resolver" => &config.resolvers[0],
            _ => &config.downloaders[0],
        };
        let exe = ext.program.clone();
        install_script(&exe, script);
    };
    install(
        "catalog",
        r#"#!/bin/sh
[ "$1" = "--search" ] && [ "$2" = "Artist Song" ] || exit 2
printf '%s\n' '@flacora {"event":"catalog","page":{"items":[{"kind":"track","title":"Song","detail":"Artist","url":"https://deezer.com/track/42"}]}}'
"#,
    );
    install(
        "resolver",
        r#"#!/bin/sh
[ "$1" = "https://deezer.com/track/42" ] || exit 2
printf '%s\n' '@flacora {"event":"recording","duration_ms":2000}' '@flacora {"event":"track","title":"Song","artist":"Artist"}'
"#,
    );
    install(
        "downloader",
        r#"#!/bin/sh
[ "$1" = "https://deezer.com/track/42" ] && [ "$2" = "--output" ] && [ "$4" = "--quality" ] && [ "$5" = "best" ] || exit 2
cp fixture.flac "$3/audio.flac" || exit 3
printf '@flacora {"event":"saved","path":"%s/audio.flac"}\n' "$3" >&2
"#,
    );
    let config = Config::load(root.path().into(), "catalog,resolver,downloader").unwrap();
    let bytes = STANDARD
        .decode(include_str!("../../tests/fixtures/audio-quality/flacora-tagged.flac.b64").trim())
        .unwrap();
    std::fs::write(config.downloaders[0].data.join("fixture.flac"), &bytes).unwrap();
    let tracks = search_with(
        &config,
        "Artist Song",
        &["Song".into()],
        &|| true,
        |_, _| None,
    )
    .unwrap();
    assert_eq!(tracks.len(), 1);
    let c = candidate(&tracks[0].external_id).unwrap();
    let dest = tempfile::tempdir().unwrap();
    let result = prepare_with(&config, &c, dest.path(), |_| true).unwrap();
    assert_eq!(std::fs::read(&result.path).unwrap(), bytes);
    drop(result);
    assert_eq!(std::fs::read_dir(dest.path()).unwrap().count(), 0);
}

#[cfg(unix)]
#[test]
fn storage_prepare_rediscovers_a_cold_catalog_by_the_artist_title_hint() {
    let root = tempfile::tempdir().unwrap();
    fake(root.path(), "catalog", "metadata", true);
    fake(root.path(), "downloader", "downloader", false);
    let install = |id: &str, script: &str| {
        let config = Config::load(root.path().into(), "catalog,downloader").unwrap();
        let exe = match id {
            "catalog" => config.catalog[0].program.clone(),
            _ => config.downloaders[0].program.clone(),
        };
        install_script(&exe, script);
    };
    install(
        "catalog",
        r#"#!/bin/sh
[ "$1" = "--search" ] && [ "$2" = "Artist Song" ] || exit 2
printf '%s\n' '@flacora {"event":"catalog","page":{"items":[{"kind":"track","title":"Song","detail":"Artist","duration_ms":2000,"url":"https://deezer.com/track/777"}]}}'
"#,
    );
    install(
        "downloader",
        r#"#!/bin/sh
[ "$1" = "https://deezer.com/track/777" ] && [ "$2" = "--output" ] && [ "$4" = "--quality" ] && [ "$5" = "best" ] || exit 2
cp fixture.flac "$3/audio.flac" || exit 3
printf '@flacora {"event":"saved","path":"%s/audio.flac"}\n' "$3" >&2
"#,
    );
    let config = Config::load(root.path().into(), "catalog,downloader").unwrap();
    let bytes = STANDARD
        .decode(include_str!("../../tests/fixtures/audio-quality/flacora-tagged.flac.b64").trim())
        .unwrap();
    std::fs::write(config.downloaders[0].data.join("fixture.flac"), &bytes).unwrap();
    std::env::set_var("MEOWWAVE_FLACORA_HOME", root.path());
    std::env::set_var("MEOWWAVE_FLACORA_EXTENSIONS", "catalog,downloader");
    // Storage keeps no search cache: the "Artist Song" hint alone must
    // rediscover the exact descriptor before downloading it.
    let id: String = Sha256::digest(b"https://deezer.com/track/777")
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert!(candidate(&id).is_none());
    let dest = tempfile::tempdir().unwrap();
    let result = prepare(&id, "Artist Song", dest.path(), |_| true).unwrap();
    assert_eq!(std::fs::read(&result.path).unwrap(), bytes);
}

#[test]
fn public_deezer_evidence_requires_exact_recording_id_and_real_duration() {
    let url = track_url("https://www.deezer.com/track/2411439855").unwrap();
    assert_eq!(metadata::deezer_id(&url), Some(2411439855));
    assert!(metadata::deezer_id(
        &Url::parse("https://deezer.com.evil.test/track/2411439855").unwrap()
    )
    .is_none());
    let raw = json!({"id":2411439855_u64,"title":"more than words","artist":{"name":"Hitsujibungaku"},"duration":289,"isrc":"JPU902303487"});
    let evidence = metadata::parse_deezer(2411439855, &raw).unwrap();
    assert_eq!(evidence[0]["duration_ms"], 289000);
    assert!(metadata::parse_deezer(42, &raw).is_none());
    let mut invalid = raw;
    invalid["duration"] = json!(0);
    assert!(metadata::parse_deezer(2411439855, &invalid).is_none());
}

#[cfg(unix)]
#[test]
fn catalog_without_duration_uses_exact_public_metadata_before_resolver() {
    let root = tempfile::tempdir().unwrap();
    fake(root.path(), "catalog", "metadata", true);
    fake(root.path(), "downloader", "downloader", false);
    let config = Config::load(root.path().into(), "catalog,downloader").unwrap();
    let program = &config.catalog[0].program;
    install_script(
        program,
        r#"#!/bin/sh
printf '%s\n' '@flacora {"event":"catalog","page":{"items":[{"kind":"track","title":"more than words","detail":"Hitsujibungaku","url":"https://www.deezer.com/track/2411439855"}]}}'
"#,
    );
    let tracks = search_with(&config, "Hitsujibungaku more than words", &["more than words".into()], &|| true, |url, _| {
        let id = metadata::deezer_id(url)?;
        metadata::parse_deezer(id, &json!({"id":2411439855_u64,"title":"more than words","artist":{"name":"Hitsujibungaku"},"duration":289}))
    }).unwrap();
    assert_eq!(tracks.len(), 1);
    assert_eq!(tracks[0].duration_ms, Some(289000));
    assert!(crate::matching::matches_track(
        "Hitsujibungaku",
        "more than words",
        289173,
        &tracks[0]
    ));
    assert!(!crate::matching::matches_track(
        "Hitsujibungaku",
        "more than words",
        200000,
        &tracks[0]
    ));
}

#[test]
fn nereus_uses_highest_flac_with_only_cd_fallback_and_flacora_ffmpeg_home() {
    let root = tempfile::tempdir().unwrap();
    fake(root.path(), "catalog", "metadata", true);
    fake(root.path(), "nereus", "downloader", false);
    let path = root.path().join("extensions/nereus/extension.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    m["requires"] = json!(["ffmpeg"]);
    m["options"] = json!([
        {"choices":[{"value":"lossless","audio_quality":"cd"},{"value":"hires","audio_quality":"hires"}],"args":["--quality","{value}"],"default":"lossless"},
        {"choices":[{"value":"off","allow_lower_quality":false},{"value":"cd","allow_lower_quality":true},{"value":"mp3","allow_lower_quality":true}],"args":["--fallback","{value}"],"default":"off"}
    ]);
    std::fs::write(path, m.to_string()).unwrap();
    let config = Config::load(root.path().into(), "catalog,nereus").unwrap();
    let ext = &config.downloaders[0];
    let url = track_url("https://tidal.com/track/42").unwrap();
    let (rank, args) = ext.download_args(&url, root.path()).unwrap();
    assert_eq!(rank, 2);
    assert_eq!(&args[3..], ["--quality", "hires", "--fallback", "cd"]);
    assert_eq!(
        ext.ffmpeg_home(),
        Some(root.path().canonicalize().unwrap().as_path())
    );
}

#[test]
fn resolver_can_supply_tidal_link_without_overwriting_verified_recording() {
    let root = tempfile::tempdir().unwrap();
    fake(root.path(), "catalog", "metadata", true);
    fake(root.path(), "downloader", "downloader", false);
    let path = root.path().join("extensions/downloader/extension.json");
    let mut m: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    m["hosts"] = json!(["tidal.com"]);
    std::fs::write(path, m.to_string()).unwrap();
    let config = Config::load(root.path().into(), "catalog,downloader").unwrap();
    let item = json!({"kind":"track","title":"Song","detail":"Artist","url":"https://deezer.com/track/42"});
    let mut evidence = vec![
        json!({"event":"recording","duration_ms":289000,"isrc":"JPU902303487"}),
        json!({"event":"track","title":"Song","artist":"Artist"}),
    ];
    let links = json!({"event":"links","links":{"Tidal":"https://tidal.com/track/99"}});
    assert!(build_candidate(&item, &evidence, &config, root.path()).is_none());
    metadata::merge_resolver_evidence(
        &mut evidence,
        vec![
            json!({"event":"recording","duration_ms":100000}),
            links.clone(),
        ],
    );
    assert!(build_candidate(&item, &evidence, &config, root.path()).is_none());
    metadata::merge_resolver_evidence(
        &mut evidence,
        vec![json!({"event":"recording","ambiguous":true}), links.clone()],
    );
    assert!(build_candidate(&item, &evidence, &config, root.path()).is_none());
    metadata::merge_resolver_evidence(&mut evidence, vec![links]);
    let candidate = build_candidate(&item, &evidence, &config, root.path()).unwrap();
    assert_eq!(candidate.track.duration_ms, Some(289000));
    assert_eq!(candidate.urls[1].as_str(), "https://tidal.com/track/99");
}

#[test]
fn tidal_public_page_confirms_exact_id_duration_and_isrc() {
    let url = track_url("https://tidal.com/track/310891031").unwrap();
    assert_eq!(metadata::tidal_id(&url), Some(310891031));
    assert!(metadata::tidal_id(
        &Url::parse("https://tidal.com.evil.test/track/310891031").unwrap()
    )
    .is_none());
    let html = r#"<script type="application/ld+json">{"@type":"MusicRecording","@id":"https://tidal.com/track/310891031","url":"https://tidal.com/track/310891031","byArtist":[{"name":"Hitsujibungaku"}],"duration":"PT4M50S","isrcCode":"JPU902303487","name":"more than words"}</script>"#;
    let evidence = metadata::parse_tidal(310891031, html).unwrap();
    assert_eq!(evidence[0]["duration_ms"], 290000);
    assert_eq!(evidence[0]["isrc"], "JPU902303487");
    assert!(metadata::parse_tidal(1, html).is_none());
    for invalid in ["PT0S", "PT999H", "PT1S1M", "PT", "P4M", "PT4M50"] {
        assert!(metadata::parse_tidal(310891031, &html.replace("PT4M50S", invalid)).is_none());
    }
    let root = tempfile::tempdir().unwrap();
    fake(root.path(), "catalog", "metadata", true);
    fake(root.path(), "downloader", "downloader", false);
    let config = Config::load(root.path().into(), "catalog,downloader").unwrap();
    let item = json!({"kind":"track","title":"more than words","detail":"Hitsujibungaku","url":"https://tidal.com/track/310891031"});
    let c = build_candidate(&item, &evidence, &config, root.path()).unwrap();
    assert!(crate::matching::matches_track(
        "Hitsujibungaku",
        "more than words",
        289173,
        &c.track
    ));
}

#[cfg(unix)]
mod diagnostics;

mod duration;

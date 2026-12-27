use super::*;
use serde_json::{json, Value};

fn query() -> LyricsQuery {
    LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: Some("Album".into()),
        duration_ms: Some(180_000),
        external_id: None,
        version_kind: Some("original".into()),
    }
}

fn fixture(id: u64, title: &str, duration: f64, synced: Option<&str>) -> Value {
    json!({
        "id": id, "trackName": title, "artistName": "Artist", "albumName": "Album",
        "duration": duration, "instrumental": false, "plainLyrics": "First line",
        "syncedLyrics": synced
    })
}

#[test]
fn search_decodes_array_and_rejects_wrong_metadata() {
    let adapter = LrclibAdapter::new(true);
    let response = json!([
        fixture(1, "Song (live)", 180.0, Some("[00:01.00]Wrong")),
        fixture(2, "Song", 190.0, Some("[00:01.00]Wrong length")),
        fixture(3, "Song", 180.0, Some("[00:01.500]Correct"))
    ]);
    let result = adapter
        .decode(&query(), response.to_string().as_bytes())
        .unwrap();
    assert_eq!(result.text.format, LyricsFormat::Lrc);
    assert_eq!(result.text.lines[0].timestamp_ms, Some(1500));
    assert_eq!(result.text.lines[0].text, "Correct");
}

#[test]
fn external_id_requires_same_id_and_metadata_and_falls_back_to_plain() {
    let adapter = LrclibAdapter::new(true);
    let mut query = query();
    query.external_id = Some("3".into());
    let url = adapter.request_url(&query).unwrap();
    assert_eq!(url.as_str(), "https://lrclib.net/api/get/3");
    let body = fixture(3, "Song", 180.0, Some("not a marker")).to_string();
    let result = adapter.decode(&query, body.as_bytes()).unwrap();
    assert_eq!(result.text.format, LyricsFormat::Plain);
    assert_eq!(result.text.lines[0].text, "First line");
    assert!(adapter
        .decode(
            &query,
            fixture(4, "Song", 180.0, None).to_string().as_bytes()
        )
        .is_err());
}

#[test]
fn ambiguous_tracks_and_invalid_requests_are_not_accepted() {
    let adapter = LrclibAdapter::new(true);
    let body = json!([
        fixture(1, "Song", 180.0, Some("[00:01.00]A")),
        fixture(2, "Song", 180.0, Some("[00:01.00]B"))
    ]);
    assert!(adapter
        .decode(&query(), body.to_string().as_bytes())
        .is_err());
    assert!(adapter.decode(&query(), b"[]").is_err());
    assert!(adapter.decode(&query(), b"bad json").is_err());
    let mut wrong = query();
    wrong.version_kind = Some("live".into());
    assert!(adapter.request_url(&wrong).is_err());
    wrong.external_id = Some("../other".into());
    assert!(adapter.request_url(&wrong).is_err());
}

#[test]
fn disabled_gate_precedes_request_construction() {
    let adapter = LrclibAdapter::new(false);
    assert_eq!(
        adapter.request_url(&query()),
        Err(LyricsError::LyricsProviderDisabled)
    );
    let enabled = LrclibAdapter::new(true);
    let url = enabled.request_url(&query()).unwrap();
    assert_eq!(url.host_str(), Some("lrclib.net"));
    assert_eq!(url.path(), "/api/search");
    assert_eq!(
        url.query_pairs().into_owned().collect::<Vec<_>>(),
        vec![
            ("track_name".into(), "Song".into()),
            ("artist_name".into(), "Artist".into()),
            ("album_name".into(), "Album".into())
        ]
    );
}

#[test]
fn unknown_version_and_alternate_release_are_searchable() {
    let adapter = LrclibAdapter::new(true);
    let mut query = query();
    query.version_kind = Some("unknown".into());
    assert!(adapter.request_url(&query).is_ok());
    let mut alternate = fixture(1, "Song", 180.0, Some("[00:01.00]Alternate"));
    alternate["albumName"] = json!("Another release");
    let body = json!([alternate.clone()]);
    assert!(adapter.decode(&query, body.to_string().as_bytes()).is_ok());
    let body = json!([
        alternate,
        fixture(2, "Song", 181.0, Some("[00:01.00]Exact album"))
    ]);
    let result = adapter.decode(&query, body.to_string().as_bytes()).unwrap();
    assert_eq!(result.text.lines[0].text, "Exact album");
    assert!(matches!(
        adapter.decode(&query, b"[]"),
        Err(LyricsError::LyricsNotFound)
    ));
}

#[test]
fn malformed_search_rows_do_not_discard_verified_candidates() {
    let adapter = LrclibAdapter::new(true);
    let mut bad = fixture(1, "Other", 180.0, None);
    bad["duration"] = Value::Null;
    let mut good = fixture(2, "Song", 180.0, Some("[00:01.00]Correct"));
    good["albumName"] = Value::Null;
    let body = json!([bad.clone(), good.clone()]);
    let result = adapter
        .decode(&query(), body.to_string().as_bytes())
        .unwrap();
    assert_eq!(result.text.lines[0].text, "Correct");
    assert_eq!(
        adapter
            .decode(&query(), json!([bad]).to_string().as_bytes())
            .err(),
        Some(LyricsError::LyricsUnavailable)
    );
    good["duration"] = json!(190.0);
    assert_eq!(
        adapter
            .decode(&query(), json!([good]).to_string().as_bytes())
            .err(),
        Some(LyricsError::LyricsNotFound)
    );
}

#[test]
fn exact_metadata_fallback_checks_duration_and_identity() {
    let adapter = LrclibAdapter::new(true);
    let url = adapter.exact_url(&query()).unwrap();
    assert_eq!(url.path(), "/api/get");
    assert!(url
        .query_pairs()
        .any(|(key, value)| key == "duration" && value == "180"));
    let body = fixture(1, "Song", 180.0, Some("[00:01.00]Correct"));
    let text = adapter
        .decode_exact(&query(), body.to_string().as_bytes())
        .unwrap();
    assert_eq!(text.text.format, LyricsFormat::Lrc);
    assert!(adapter
        .decode_exact(
            &query(),
            fixture(2, "Other", 180.0, None).to_string().as_bytes()
        )
        .is_err());
    assert!(adapter
        .decode_exact(
            &query(),
            fixture(3, "Song", 190.0, None).to_string().as_bytes()
        )
        .is_err());
}

#[test]
fn response_variants_keep_strict_identity_and_duration_checks() {
    let adapter = LrclibAdapter::new(true);
    let mut row = fixture(1, "Song", 180.0, Some("[00:01.00]Correct"));
    row["duration"] = json!("180.0");
    row["instrumental"] = Value::Null;
    let body = format!("\u{feff}{}", json!([row.clone()]));
    assert!(adapter.decode(&query(), body.as_bytes()).is_ok());
    assert!(adapter
        .decode_exact(&query(), row.to_string().as_bytes())
        .is_ok());
    row["duration"] = json!("190.0");
    assert_eq!(
        adapter
            .decode_exact(&query(), row.to_string().as_bytes())
            .err(),
        Some(LyricsError::LyricsNotFound)
    );
}

#[test]
fn japanese_cover_wrapper_is_searchable_without_accepting_other_artists() {
    let adapter = LrclibAdapter::new(true);
    let mut query = query();
    query.title = "【Artist】 Song 歌いました".into();
    query.version_kind = Some("cover".into());
    let url = adapter.request_url(&query).unwrap();
    assert!(url
        .query_pairs()
        .any(|(key, value)| key == "track_name" && value == "Song"));
    let mut row = fixture(1, "Song", 180.0, Some("[00:01.00]Correct"));
    assert!(adapter
        .decode_exact(&query, row.to_string().as_bytes())
        .is_ok());
    row["artistName"] = json!("Original artist");
    assert!(adapter
        .decode_exact(&query, row.to_string().as_bytes())
        .is_err());
    query.title = "【Other】 Song 歌いました".into();
    assert!(adapter.request_url(&query).is_err());
}

#[test]
fn punctuation_equivalence_does_not_remove_version_markers() {
    let adapter = LrclibAdapter::new(true);
    let mut query = query();
    query.title = "It’s a Song ［Reload］".into();
    assert!(adapter
        .decode_exact(
            &query,
            fixture(1, "It's a Song [Reload]", 180.0, None)
                .to_string()
                .as_bytes(),
        )
        .is_ok());
    assert!(adapter
        .decode_exact(
            &query,
            fixture(1, "It's a Song", 180.0, None)
                .to_string()
                .as_bytes(),
        )
        .is_err());
}

#[test]
fn lightweight_search_selects_unique_verified_candidate_only() {
    let adapter = LrclibAdapter::new(true);
    let summary = |id, title, duration, album, synced| {
        json!({
            "id": id, "trackName": title, "artistName": "Artist", "albumName": album,
            "duration": duration, "instrumental": false, "hasPlainLyrics": true,
            "hasSyncedLyrics": synced, "hasLyricsfile": true
        })
    };
    let good = summary(3, "Song", 180.0, "Album", true);
    let rows = json!([
        summary(1, "Song (live)", 180.0, "Album", true),
        summary(2, "Song", 185.0, "Album", true),
        summary(4, "Song", 180.0, "Album", false),
        good.clone(),
        summary(5, "Song", 180.0, "Other album", true)
    ]);
    assert_eq!(
        adapter.summary_candidate(&query(), rows.to_string().as_bytes()),
        Ok(Some(3))
    );
    let tied = json!([good, summary(6, "Song", 180.0, "Album", true)]);
    assert_eq!(
        adapter.summary_candidate(&query(), tied.to_string().as_bytes()),
        Ok(None)
    );
    assert_eq!(
        adapter.summary_candidate(&query(), b"<html>"),
        Err(LyricsError::LyricsUnavailable)
    );
}

#[test]
fn word_sync_payload_is_ignored_when_decoding_v1_record() {
    let adapter = LrclibAdapter::new(true);
    let mut row = fixture(1, "Song", 180.0, Some("[00:01.00]Synthetic"));
    row["name"] = json!("Song");
    row["hasWordSync"] = json!(true);
    row["lyricsfile"] = json!("synthetic metadata\n".repeat(65_536));
    let body = row.to_string();
    assert!(body.len() > 512 * 1024);
    let resolved = adapter.decode_exact(&query(), body.as_bytes()).unwrap();
    assert_eq!(resolved.text.lines[0].text, "Synthetic");
    assert!(!resolved.original.contains("lyricsfile"));
    assert!(resolved.original.len() < 1024);
}

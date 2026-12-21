use super::*;

#[test]
fn validates_contact_and_rejects_header_injection() {
    assert!(contact_header("maintainer@example.org").is_some());
    for bad in [
        "",
        "fake",
        "x@y",
        "x@example.org\r\nX-Test: bad",
        "x@.org",
        "a@x@y.org",
    ] {
        assert!(contact_header(bad).is_none());
    }
}

#[test]
fn picks_a_unique_exact_candidate_and_never_trusts_provider_paths() {
    let mut query = LyricsQuery {
        title: "Fixture".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: Some(123_000),
        external_id: None,
        version_kind: None,
    };
    let hit = |isrc: &str| serde_json::json!({"title":"Fixture","artist":"Artist","duration":123.1,"isrc":isrc});
    let json =
        serde_json::json!({"hits":[hit("../../path"),hit("USAAA2400001"),hit("USAAA2400001")]});
    assert_eq!(
        select(json.to_string().as_bytes(), &query).unwrap().0,
        "USAAA2400001"
    );
    let ambiguous = serde_json::json!({"hits":[hit("USAAA2400001"),hit("USAAA2400002")]});
    assert!(matches!(
        select(ambiguous.to_string().as_bytes(), &query),
        Err(NetworkFailure::NoMatch)
    ));
    query.external_id = Some("USAAA2400002".into());
    assert_eq!(
        select(ambiguous.to_string().as_bytes(), &query).unwrap().0,
        "USAAA2400002"
    );
    query.version_kind = Some("live".into());
    assert!(matches!(
        select(ambiguous.to_string().as_bytes(), &query),
        Err(NetworkFailure::NoMatch)
    ));
}

/// Live, manual diagnostic: no response text and no contact address printed.
#[tokio::test]
#[ignore = "needs the configured project's public email and a live request"]
async fn lrc_red_live_smoke() {
    let contact = std::env::var("MEOWWAVE_MUSICBRAINZ_CONTACT")
        .expect("set the project's public contact for this explicit live test");
    let client = LrcRedClient::from_contact(contact.trim()).expect("valid contact email");
    let query = LyricsQuery {
        title: std::env::var("MEOWWAVE_LYRICS_TEST_TITLE").expect("recording title"),
        artist: std::env::var("MEOWWAVE_LYRICS_TEST_ARTIST").expect("recording artist"),
        album: None,
        duration_ms: Some(
            std::env::var("MEOWWAVE_LYRICS_TEST_DURATION_MS")
                .expect("duration in milliseconds")
                .parse()
                .expect("positive integer"),
        ),
        external_id: std::env::var("MEOWWAVE_LYRICS_TEST_ISRC").ok(),
        version_kind: None,
    };
    let candidate = client
        .resolve(&query)
        .await
        .expect("a unique verified lyric");
    assert!(!candidate.response.text.lines.is_empty());
    assert!(candidate.response.metadata.is_some());
}

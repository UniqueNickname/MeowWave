use super::*;
use crate::lyrics::provider::{LicensePolicy, LyricsProvider};
use crate::lyrics::{LyricsError, LyricsFormat, LyricsQuery};

/// Fixture bodies mimic LRCLIB API JSON responses. Tests run on fixtures
/// without network (docs/LYRICS.md, TESTING.md).

#[test]
fn success_fixture_maps_sync_lyrics_to_lrc() {
    // Fixture: LRCLIB response with syncLyrics (LRC) and plainLyrics.
    let body = serde_json::json!({
        "syncLyrics": "[00:30.00]First line\n[02:30.50]Second line",
        "plainLyrics": "First line\nSecond line",
    })
    .to_string();
    let adapter = LrclibAdapter::new(true);
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: None,
    };
    // Fixture fetcher returns the body without network.
    let fetch = |_: &Url| Ok(body.clone());
    let text = adapter.resolve(&query, fetch).unwrap();
    // LRC preferred over plain (ADR-13).
    assert_eq!(text.format, LyricsFormat::Lrc);
    assert_eq!(text.lines.len(), 2);
    assert_eq!(text.lines[0].timestamp_ms, Some(30_000));
    assert_eq!(text.lines[1].timestamp_ms, Some(150_500));
}

#[test]
fn success_fixture_maps_plain_only_to_plain() {
    // Fixture: response with plainLyrics only (no syncLyrics).
    let body = serde_json::json!({
        "plainLyrics": "Line A\nLine B",
    })
    .to_string();
    let adapter = LrclibAdapter::new(true);
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: None,
    };
    let fetch = |_: &Url| Ok(body.clone());
    let text = adapter.resolve(&query, fetch).unwrap();
    assert_eq!(text.format, LyricsFormat::Plain);
    assert_eq!(text.lines.len(), 2);
    assert_eq!(text.lines[0].text, "Line A");
    assert_eq!(text.lines[1].text, "Line B");
}

#[test]
fn success_fixture_maps_external_id_to_lrc() {
    // Fixture: external-ID path (get_url) with syncLyrics.
    let body = serde_json::json!({
        "syncLyrics": "[00:30.00]Only line",
    })
    .to_string();
    let adapter = LrclibAdapter::new(true);
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: Some("ext-123".into()),
    };
    let fetch = |url: &Url| {
        // Verify external-ID URL is built from the id.
        assert_eq!(url.as_str(), "https://lrclib.net/api/get/ext-123");
        Ok(body.clone())
    };
    let text = adapter.resolve(&query, fetch).unwrap();
    assert_eq!(text.format, LyricsFormat::Lrc);
    assert_eq!(text.lines.len(), 1);
}

#[test]
fn empty_fixture_returns_lyrics_unavailable() {
    // Fixture: response with no lyrics fields (empty).
    let body = serde_json::json!({
        "trackName": "Song",
        "artistName": "Artist",
    })
    .to_string();
    let adapter = LrclibAdapter::new(true);
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: None,
    };
    let fetch = |_: &Url| Ok(body.clone());
    assert_eq!(
        adapter.resolve(&query, fetch),
        Err(LyricsError::LyricsUnavailable)
    );
}

#[test]
fn error_fixture_unparsable_json_returns_stable_error() {
    // Fixture: invalid JSON → stable error, no network crash.
    let body = "not a json".to_string();
    let adapter = LrclibAdapter::new(true);
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: None,
    };
    let fetch = |_: &Url| Ok(body.clone());
    assert_eq!(
        adapter.resolve(&query, fetch),
        Err(LyricsError::LyricsUnavailable)
    );
}

#[test]
fn disabled_gate_never_fetches() {
    // Disabled adapter performs no network requests (docs/LYRICS.md).
    let adapter = LrclibAdapter::new(false);
    assert!(!adapter.can_fetch());
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: None,
    };
    // Fetcher must NOT be called — disabled gate short-circuits before fetch.
    let mut fetch_called = false;
    let fetch = |_: &Url| {
        fetch_called = true;
        Ok(String::new())
    };
    assert_eq!(
        adapter.resolve(&query, fetch),
        Err(LyricsError::LyricsProviderDisabled)
    );
    assert!(!fetch_called);
}

#[test]
fn cache_denial_when_license_disallows_cache() {
    // License disallows cache → offline read denied (ADR-13, docs/LYRICS.md).
    let provider = lrclib_provider(true);
    let denied = LyricsProvider {
        name: provider.name.clone(),
        capabilities: provider.capabilities.clone(),
        cache_policy: provider.cache_policy.clone(),
        license: LicensePolicy {
            allow_display: true,
            allow_cache: false,
            allow_offline: true,
            allow_commercial: false,
        },
        enabled: true,
    };
    assert!(!denied.can_read_offline());
    // With cache allowed → offline read permitted.
    let allowed = LyricsProvider {
        name: provider.name.clone(),
        capabilities: provider.capabilities.clone(),
        cache_policy: provider.cache_policy.clone(),
        license: LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        enabled: true,
    };
    assert!(allowed.can_read_offline());
}

#[test]
fn permanent_cache_never_expires() {
    // LRCLIB permanent cache: expires_at absent → always valid (ADR-13).
    let adapter = LrclibAdapter::new(true);
    assert!(adapter.cache_is_valid(None, 0));
    assert!(adapter.cache_is_valid(None, u64::MAX));
}

#[test]
fn search_url_builds_metadata_query() {
    // Pure URL construction from metadata query (fixture-testable).
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: Some("Album".into()),
        duration_ms: Some(180_000),
        external_id: None,
    };
    let url = search_url(&query).unwrap();
    // track_name/artist_name/album_name/duration (duration in seconds).
    assert_eq!(url.as_str(), "https://lrclib.net/api/search?track_name=Song&artist_name=Artist&album_name=Album&duration=180");
}

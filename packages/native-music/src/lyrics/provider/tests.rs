use super::*;
use crate::lyrics::{LyricsError, LyricsFormat, LyricsQuery};

#[allow(clippy::too_many_arguments)]
fn provider(
    name: &str,
    supports_plain: bool,
    supports_lrc: bool,
    search_metadata: bool,
    search_external: bool,
    cache: CachePolicy,
    license: LicensePolicy,
    enabled: bool,
) -> ProviderPolicy {
    ProviderPolicy {
        name: name.into(),
        capabilities: ProviderCapabilities {
            supports_plain,
            supports_lrc,
            supports_timed_words: false,
            supports_timed_syllables: false,
            search_by_metadata: search_metadata,
            search_by_external_id: search_external,
        },
        cache_policy: cache,
        license,
        enabled,
    }
}

#[test]
fn disabled_provider_never_fetches() {
    let p = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Ttl(60_000),
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        false,
    );
    assert!(!p.can_fetch());
    // Disabled provider returns a stable error, no network call.
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: None,
        version_kind: None,
    };
    assert_eq!(
        p.check_query(&query),
        Err(LyricsError::LyricsProviderDisabled)
    );
}

#[test]
fn license_denied_blocks_display() {
    let p = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Ttl(60_000),
        LicensePolicy {
            allow_display: false,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: None,
        version_kind: None,
    };
    assert_eq!(p.check_query(&query), Err(LyricsError::LyricsLicenseDenied));
}

#[test]
fn offline_read_requires_license_cache_and_offline() {
    let p = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Permanent,
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    assert!(p.can_read_offline());
    // Without cache permission, offline read is denied.
    let denied = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Permanent,
        LicensePolicy {
            allow_display: true,
            allow_cache: false,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    assert!(!denied.can_read_offline());
}

#[test]
fn permanent_cache_never_expires() {
    let p = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Permanent,
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    // Permanent cache: expires_at absent → always valid.
    assert!(p.cache_is_valid(None, 0));
    assert!(p.cache_is_valid(None, u64::MAX));
}

#[test]
fn ttl_cache_expires_at_threshold() {
    let p = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Ttl(60_000),
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    // TTL 60000ms: valid when now < expiry.
    assert!(p.cache_is_valid(Some(60_000), 59_999));
    assert!(!p.cache_is_valid(Some(60_000), 60_000));
    assert!(!p.cache_is_valid(Some(60_000), 60_001));
    // No expires_at → invalid for TTL.
    assert!(!p.cache_is_valid(None, 0));
}

#[test]
fn lrc_preferred_over_plain() {
    let p = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Ttl(60_000),
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    // LRC supported → preferred format is LRC (ADR-13, docs/LYRICS.md).
    assert_eq!(p.preferred_format(), Some(LyricsFormat::Lrc));
    // Plain-only provider → preferred is Plain.
    let plain_only = provider(
        "test",
        true,
        false,
        true,
        true,
        CachePolicy::Ttl(60_000),
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    assert_eq!(plain_only.preferred_format(), Some(LyricsFormat::Plain));
    // No format support → None.
    let none = provider(
        "test",
        false,
        false,
        true,
        true,
        CachePolicy::Ttl(60_000),
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    assert_eq!(none.preferred_format(), None);
}

#[test]
fn external_id_search_takes_precedence() {
    let p = provider(
        "test",
        true,
        true,
        true,
        true,
        CachePolicy::Ttl(60_000),
        LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        true,
    );
    let query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: None,
        external_id: Some("ext-123".into()),
        version_kind: None,
    };
    // The policy admits an explicit ID; the adapter constructs the request.
    assert_eq!(p.check_query(&query), Ok(()));
}

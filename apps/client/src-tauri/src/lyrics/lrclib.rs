//! LRCLIB adapter (ADR-13, docs/LYRICS.md, MW-07).
//!
//! LRCLIB is the first active LyricsProvider for the current private scenario
//! (T-03 resolved by owner, not a license confirmation). Enabled by default
//! with a configurable gate; permanent local cache (expires_at absent);
//! offline read permitted by license; commercial use not confirmed and a
//! fresh legal check is required before public commercial distribution.
//!
//! Search by metadata or external LRCLIB ID, plain/LRC mapping (LRC preferred
//! over plain), and cache/offline resolution follow the provider license.
//! Disabled gate performs no network requests (docs/LYRICS.md).

use super::lrc::parse_lrc;
use super::provider::{CachePolicy, LicensePolicy, LyricsProvider, ProviderCapabilities};
use super::{LyricsError, LyricsFormat, LyricsLine, LyricsQuery, LyricsText};
use url::Url;

/// Fixed LRCLIB provider configuration (ADR-13, T-03).
///
/// `enabled` is the configurable gate. Per docs/LYRICS.md and ADR-13, LRCLIB
/// is enabled by default; the gate can be turned off by configuration. A
/// disabled provider performs no network requests.
pub(crate) fn lrclib_provider(enabled: bool) -> LyricsProvider {
    LyricsProvider {
        name: "lrclib".into(),
        capabilities: ProviderCapabilities {
            supports_plain: true,
            supports_lrc: true,
            search_by_metadata: true,
            search_by_external_id: true,
        },
        // Permanent cache: expires_at absent (ADR-13, docs/LYRICS.md).
        cache_policy: CachePolicy::Permanent,
        // T-03: display/cache/offline permitted for the private scenario;
        // commercial use is not confirmed and requires a fresh legal check.
        license: LicensePolicy {
            allow_display: true,
            allow_cache: true,
            allow_offline: true,
            allow_commercial: false,
        },
        enabled,
    }
}

/// Build the LRCLIB metadata-search URL from a query (track_name/artist_name/
/// album_name/duration). Pure function — fixture-testable, no network.
pub(crate) fn search_url(query: &LyricsQuery) -> Result<Url, LyricsError> {
    let mut url =
        Url::parse("https://lrclib.net/api/search").map_err(|_| LyricsError::LyricsUnavailable)?;
    url.query_pairs_mut()
        .append_pair("track_name", &query.title);
    url.query_pairs_mut()
        .append_pair("artist_name", &query.artist);
    if let Some(album) = query.album.as_ref() {
        url.query_pairs_mut().append_pair("album_name", album);
    }
    if let Some(duration) = query.duration_ms {
        // LRCLIB duration is in seconds; convert ms → s.
        url.query_pairs_mut()
            .append_pair("duration", &(duration / 1000).to_string());
    }
    Ok(url)
}

/// Build the LRCLIB external-ID URL (`/api/get/{id}`). Pure, fixture-testable.
pub(crate) fn get_url(external_id: &str) -> Result<Url, LyricsError> {
    let mut url =
        Url::parse("https://lrclib.net/api/get").map_err(|_| LyricsError::LyricsUnavailable)?;
    url.path_segments_mut()
        .map_err(|_| LyricsError::LyricsUnavailable)?
        .push(external_id);
    Ok(url)
}

/// Map an LRCLIB JSON response body to `LyricsText`.
///
/// Prefer `syncLyrics` (LRC) over `plainLyrics` (Plain) per ADR-13. Parse the
/// LRC via the existing parser; if the LRC is empty/unparseable, fall back to
/// plain. No lyrics at all → `LyricsUnavailable` (empty response).
pub(crate) fn map_response(body: &str) -> Result<LyricsText, LyricsError> {
    let parsed: serde_json::Value =
        serde_json::from_str(body).map_err(|_| LyricsError::LyricsUnavailable)?;
    let sync = parsed.get("syncLyrics").and_then(|v| v.as_str());
    let plain = parsed.get("plainLyrics").and_then(|v| v.as_str());

    // LRC preferred (ADR-13, docs/LYRICS.md).
    if let Some(sync) = sync {
        if let Some(text) = parse_lrc(sync) {
            return Ok(text);
        }
        // Empty/unparseable LRC → fall back to plain (docs/LYRICS.md).
    }
    if let Some(plain) = plain {
        let lines: Vec<LyricsLine> = plain
            .lines()
            .map(|l| LyricsLine {
                timestamp_ms: None,
                text: l.trim().to_string(),
            })
            .collect();
        if !lines.is_empty() {
            return Ok(LyricsText {
                format: LyricsFormat::Plain,
                lines,
                offset_ms: 0,
            });
        }
    }
    // No lyrics → empty response.
    Err(LyricsError::LyricsUnavailable)
}

/// The LRCLIB adapter: resolves a query through the provider config, builds
/// the URL, fetches the response, and maps it. Disabled gate → no requests.
///
/// `fetch` is injected so tests can supply fixture bodies without network.
pub(crate) struct LrclibAdapter {
    provider: LyricsProvider,
}

impl LrclibAdapter {
    pub fn new(enabled: bool) -> Self {
        Self {
            provider: lrclib_provider(enabled),
        }
    }

    /// Policy gate: disabled provider never fetches (docs/LYRICS.md).
    pub fn can_fetch(&self) -> bool {
        self.provider.can_fetch()
    }

    /// Resolve a query. Checks gate/license/capabilities, builds the URL,
    /// calls the injected fetcher for the response body, and maps it.
    /// Fixture-testable without network.
    pub fn resolve<F>(&self, query: &LyricsQuery, fetch: F) -> Result<LyricsText, LyricsError>
    where
        F: FnOnce(&Url) -> Result<String, LyricsError>,
    {
        // Disabled gate → stable error, no network call.
        if !self.provider.enabled {
            return Err(LyricsError::LyricsProviderDisabled);
        }
        if !self.provider.license.allow_display {
            return Err(LyricsError::LyricsLicenseDenied);
        }
        // External ID search takes precedence when declared.
        if self.provider.capabilities.search_by_external_id {
            if let Some(id) = query.external_id.as_ref() {
                let url = get_url(id)?;
                let body = fetch(&url)?;
                return map_response(&body);
            }
        }
        if self.provider.capabilities.search_by_metadata {
            let url = search_url(query)?;
            let body = fetch(&url)?;
            return map_response(&body);
        }
        Err(LyricsError::LyricsFormatUnsupported)
    }

    /// Offline cache validity under the provider license (permanent cache,
    /// expires_at absent). Offline read is permitted only when the license
    /// allows cache and offline (ADR-13, docs/LYRICS.md).
    pub fn cache_is_valid(&self, expires_at: Option<u64>, now: u64) -> bool {
        self.provider.cache_is_valid(expires_at, now)
    }

    /// Whether cached text may be read offline (license-gated).
    pub fn can_read_offline(&self) -> bool {
        self.provider.can_read_offline()
    }
}

#[cfg(test)]
mod tests;

//! LyricsProvider policy (ADR-13, ADR-07, docs/LYRICS.md).
//!
//! Every provider declares its capabilities (plain/LRC, metadata or external
//! ID search) and its cache/licensing rules. Cache rules are stored together
//! with the text; offline reading is permitted only by the provider license.

use reqwest::Url;
use serde::{Deserialize, Serialize};

use super::{LyricsError, LyricsQuery, LyricsText};

/// What a provider can do: search mode and supported text formats.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCapabilities {
    pub supports_plain: bool,
    pub supports_lrc: bool,
    pub supports_timed_words: bool,
    pub supports_timed_syllables: bool,
    pub search_by_metadata: bool,
    pub search_by_external_id: bool,
}

/// Cache policy: TTL in milliseconds, or permanent (no expiry) when the
/// provider license permits indefinite local storage (ADR-13, LRCLIB policy).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CachePolicy {
    Ttl(u64),
    Permanent,
}

/// Licensing rules governing display, caching, offline reading and commercial
/// use. Offline access is permitted only when the license allows it (ADR-07,
/// ADR-13).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LicensePolicy {
    pub allow_display: bool,
    pub allow_cache: bool,
    pub allow_offline: bool,
    pub allow_commercial: bool,
}

/// A registered lyrics provider with its declared capabilities and rules.
#[derive(Debug, Clone)]
pub struct ProviderPolicy {
    pub name: String,
    pub capabilities: ProviderCapabilities,
    pub cache_policy: CachePolicy,
    pub license: LicensePolicy,
    pub enabled: bool,
}

impl ProviderPolicy {
    /// Whether a network fetch is allowed right now. Disabled providers never
    /// perform network calls (docs/LYRICS.md: выключенный гейт).
    pub fn can_fetch(&self) -> bool {
        self.enabled && self.license.allow_display
    }

    /// Whether cached text may be read offline. Offline mode reads only
    /// permitted cached text (docs/LYRICS.md, ADR-13).
    pub fn can_read_offline(&self) -> bool {
        self.license.allow_display && self.license.allow_offline && self.license.allow_cache
    }

    /// Whether the cached entry is still valid by TTL, or permanent.
    pub fn cache_is_valid(&self, expires_at: Option<u64>, now: u64) -> bool {
        match self.cache_policy {
            CachePolicy::Permanent => true,
            CachePolicy::Ttl(_) => expires_at.map(|expiry| now < expiry).unwrap_or(false),
        }
    }

    /// Prefer LRC over plain when both are supported (ADR-13, docs/LYRICS.md:
    /// приоритет LRC над plain).
    pub fn preferred_format(&self) -> Option<super::LyricsFormat> {
        use super::LyricsFormat;
        if self.capabilities.supports_lrc {
            Some(LyricsFormat::Lrc)
        } else if self.capabilities.supports_plain {
            Some(LyricsFormat::Plain)
        } else {
            None
        }
    }

    pub fn check_query(&self, query: &LyricsQuery) -> Result<(), LyricsError> {
        if !self.enabled {
            return Err(LyricsError::LyricsProviderDisabled);
        }
        if !self.license.allow_display {
            return Err(LyricsError::LyricsLicenseDenied);
        }
        if self.capabilities.search_by_external_id && query.external_id.is_some()
            || self.capabilities.search_by_metadata
        {
            return Ok(());
        }
        Err(LyricsError::LyricsFormatUnsupported)
    }
}

pub struct ResolvedLyrics {
    pub text: LyricsText,
    pub original: String,
    pub metadata: Option<super::candidate::CandidateMetadata>,
}

impl ResolvedLyrics {
    pub fn scoped_metadata(
        &self,
        provider: &str,
        recording_id: &str,
        asset_id: Option<&str>,
        duration_ms: Option<u64>,
    ) -> Option<super::candidate::CandidateMetadata> {
        let mut metadata = self.metadata.clone()?;
        metadata.recording_id = Some(recording_id.to_owned());
        metadata.asset_id = asset_id.map(str::to_owned);
        metadata
            .valid(provider, &self.text, duration_ms)
            .then_some(metadata)
    }
}

/// Provider-specific request construction and decoding are separate from transport.
pub trait LyricsProvider {
    fn policy(&self) -> &ProviderPolicy;
    fn request_url(&self, query: &LyricsQuery) -> Result<Url, LyricsError>;
    fn decode(&self, query: &LyricsQuery, bytes: &[u8]) -> Result<ResolvedLyrics, LyricsError>;
}

#[cfg(test)]
mod tests;

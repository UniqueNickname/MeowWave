//! Byte-level provenance. Descriptor identifiers are not filenames or URLs.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};

use crate::{provider_registry::ProviderId, MusicProvider};

pub const LOCAL_FILE_HEADER: &str = "x-meowwave-audio-local-file";
pub const ORIGIN_HEADER: &str = "x-meowwave-audio-origin";
pub const MAX_ORIGIN_BYTES: usize = 768;

pub const DECLARED_IMPORT_ORIGIN_HEADER: &str = "x-meowwave-audio-import-label";
const MAX_DECLARED_TEXT: usize = 80;
const MAX_DECLARED_HEADER: usize = 427;

/// A manual label is presentation data, never a provider identifier or URL.
pub fn validate_declared_origin(raw: &str) -> Option<&str> {
    if raw.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')) {
        return None;
    }
    let text = raw.trim();
    (!text.is_empty() && text.chars().count() <= MAX_DECLARED_TEXT).then_some(text)
}

pub fn declared_origin_header(raw: &str) -> Option<String> {
    Some(URL_SAFE_NO_PAD.encode(validate_declared_origin(raw)?.as_bytes()))
}

pub fn declared_origin_from_header(raw: &str) -> Option<String> {
    if raw.len() > MAX_DECLARED_HEADER {
        return None;
    }
    let bytes = URL_SAFE_NO_PAD.decode(raw).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    validate_declared_origin(text).map(str::to_owned)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Delivery {
    Direct,
    Storage,
    LocalImport,
    Manual,
    ClientFallback,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Method {
    ProviderDownload,
    ManualSelection,
    ManualEdit,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Confidence {
    VerifiedDescriptor,
    ClientReported,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AudioOrigin {
    pub provider: ProviderId,
    pub external_key: String,
    pub canonical_url: Option<String>,
    pub method: Method,
    pub observed_at_ms: Option<i64>,
    pub confidence: Confidence,
}

impl AudioOrigin {
    pub fn descriptor(
        provider: MusicProvider,
        key: &str,
        method: Method,
        observed_at_ms: Option<i64>,
    ) -> Option<Self> {
        provider.valid_id(key).then_some(())?;
        Some(Self {
            provider: provider.definition().id,
            external_key: key.to_owned(),
            canonical_url: public_url(provider.definition().id, key),
            method,
            observed_at_ms,
            confidence: Confidence::VerifiedDescriptor,
        })
    }

    pub fn manual_vk(owner: i64, track: i64) -> Option<Self> {
        let key = format!("{owner}_{track}");
        valid_vk_key(&key).then_some(())?;
        Some(Self {
            provider: ProviderId::VkMusic,
            external_key: key,
            canonical_url: None,
            method: Method::ManualSelection,
            observed_at_ms: None,
            confidence: Confidence::VerifiedDescriptor,
        })
    }

    /// Only typed IDs and the canonical projection can cross the trust boundary.
    pub fn validated(mut self) -> Option<Self> {
        let valid = match self.provider {
            ProviderId::Youtube => MusicProvider::Youtube.valid_id(&self.external_key),
            ProviderId::Soundcloud => MusicProvider::Soundcloud.valid_id(&self.external_key),
            ProviderId::HitmosFm => MusicProvider::HitmosFm.valid_id(&self.external_key),
            ProviderId::Bandcamp => MusicProvider::Bandcamp.valid_id(&self.external_key),
            ProviderId::Netease => MusicProvider::Netease.valid_id(&self.external_key),
            ProviderId::Flacora => MusicProvider::Flacora.valid_id(&self.external_key),
            ProviderId::Monochrome => MusicProvider::Monochrome.valid_id(&self.external_key),
            ProviderId::Khinsider => {
                crate::khinsider::SongPage::from_key(&self.external_key).is_some()
            }
            ProviderId::VkMusic => {
                valid_vk_key(&self.external_key) && self.method == Method::ManualSelection
            }
        };
        (valid && self.observed_at_ms.is_none_or(|time| time > 0)).then_some(())?;
        let canonical = public_url(self.provider, &self.external_key);
        if self.canonical_url.is_some() && self.canonical_url != canonical {
            return None;
        }
        self.canonical_url = canonical;
        Some(self)
    }

    pub fn from_header(value: &str) -> Option<Self> {
        (value.len() <= MAX_ORIGIN_BYTES && value.is_ascii()).then_some(())?;
        serde_json::from_str::<Self>(value).ok()?.validated()
    }

    pub fn header_value(&self) -> Option<String> {
        let normalized = self.clone().validated()?;
        let value = serde_json::to_string(&normalized).ok()?;
        (value.len() <= MAX_ORIGIN_BYTES && value.is_ascii()).then_some(value)
    }

    /// Verified upload bytes don't prove the origin assertion supplied by a client.
    pub fn as_client_report(mut self, received_at_ms: i64) -> Self {
        self.confidence = Confidence::ClientReported;
        self.observed_at_ms = self.observed_at_ms.filter(|value| *value <= received_at_ms);
        self
    }
}

fn valid_vk_key(value: &str) -> bool {
    value.len() <= 41 && value.split_once('_').is_some_and(|(owner, track)| {
        let owner = owner.parse::<i64>();
        let track = track.parse::<i64>();
        matches!((owner, track), (Ok(owner), Ok(track)) if owner != 0 && track > 0 && value == format!("{owner}_{track}"))
    })
}

fn public_url(provider: ProviderId, key: &str) -> Option<String> {
    match provider {
        ProviderId::Youtube => Some(format!("https://www.youtube.com/watch?v={key}")),
        ProviderId::Soundcloud => Some(format!("https://api.soundcloud.com/tracks/{key}")),
        ProviderId::Netease => Some(format!("https://music.163.com/song?id={key}")),
        ProviderId::Khinsider => {
            crate::khinsider::SongPage::from_key(key).map(|page| page.url().to_string())
        }
        ProviderId::HitmosFm
        | ProviderId::VkMusic
        | ProviderId::Bandcamp
        | ProviderId::Flacora
        | ProviderId::Monochrome => None,
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AudioProvenance {
    pub downloaded_via: Delivery,
    pub origin: Option<AudioOrigin>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub measured_audio: Option<MeasuredAudio>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub local_file: bool,
    // Only carried in the receiving client's copy, not shared asset metadata.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub declared_import_origin: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MeasuredAudio {
    pub container: String,
    pub codec: String,
    pub bitrate: Option<i64>,
    pub sample_rate: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bit_depth: Option<u8>,
}

impl MeasuredAudio {
    pub fn validated(self) -> Option<Self> {
        let format = |value: &str| {
            !value.is_empty()
                && value.len() <= 32
                && value
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'_')
        };
        (format(&self.container)
            && format(&self.codec)
            && self.bitrate.is_none_or(|rate| rate > 0)
            && self.sample_rate.is_none_or(|rate| rate > 0)
            && self.bit_depth.is_none_or(|depth| (1..=64).contains(&depth)))
        .then_some(self)
    }
}

impl AudioProvenance {
    pub fn new(downloaded_via: Delivery, origin: Option<AudioOrigin>) -> Self {
        Self {
            downloaded_via,
            origin: origin.and_then(AudioOrigin::validated),
            measured_audio: None,
            local_file: false,
            declared_import_origin: None,
        }
    }

    pub fn with_measured_audio(mut self, media: Option<MeasuredAudio>) -> Self {
        self.measured_audio = media.and_then(MeasuredAudio::validated);
        self
    }

    pub fn with_local_file(mut self, local_file: bool, declared: Option<&str>) -> Self {
        self.local_file = local_file && self.origin.is_none();
        self.declared_import_origin = if self.local_file {
            declared
                .and_then(validate_declared_origin)
                .map(str::to_owned)
        } else {
            None
        };
        self
    }

    pub fn unknown() -> Self {
        Self::new(Delivery::LocalImport, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declared_text_is_bounded_unicode_and_never_a_verified_origin() {
        let label = "  日本語 · Monochrome  ";
        let header = declared_origin_header(label).unwrap();
        assert_eq!(
            declared_origin_from_header(&header).as_deref(),
            Some(label.trim())
        );
        assert!(declared_origin_header("name\nheader").is_none());
        assert!(declared_origin_header("a\u{202e}b").is_none());
        assert!(declared_origin_header(&"界".repeat(81)).is_none());
        assert!(declared_origin_from_header("%%%").is_none());
        let copied =
            AudioProvenance::new(Delivery::Storage, None).with_local_file(true, Some(label));
        assert_eq!(copied.declared_import_origin.as_deref(), Some(label.trim()));
        let verified = AudioOrigin::descriptor(
            MusicProvider::Youtube,
            "ABCDEFGHIJK",
            Method::ProviderDownload,
            None,
        );
        let copied =
            AudioProvenance::new(Delivery::Storage, verified).with_local_file(true, Some(label));
        assert!(copied.declared_import_origin.is_none());
        assert!(!copied.local_file);
    }

    #[test]
    fn round_trip_preserves_a_valid_descriptor_but_never_a_secret_url() {
        let origin = AudioOrigin::descriptor(
            MusicProvider::Youtube,
            "ABCDEFGHIJK",
            Method::ProviderDownload,
            Some(1500),
        )
        .unwrap();
        assert_eq!(
            AudioOrigin::from_header(&origin.header_value().unwrap()),
            Some(origin.clone())
        );
        let downgraded = origin.clone().as_client_report(1400);
        assert_eq!(downgraded.confidence, Confidence::ClientReported);
        assert_eq!(downgraded.observed_at_ms, None);
        let mut untrusted = origin;
        untrusted.canonical_url =
            Some("https://www.youtube.com/watch?v=ABCDEFGHIJK&secret=hunter2".into());
        assert!(untrusted.validated().is_none());
        assert!(AudioOrigin::from_header(&"a".repeat(MAX_ORIGIN_BYTES + 1)).is_none());
        let mut vk = AudioOrigin::manual_vk(-123, 456).unwrap();
        vk.external_key.push_str("_personal_access_hash");
        assert!(vk.validated().is_none());
    }
}

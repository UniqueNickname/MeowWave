//! Profile/device choices and separate node-level descriptor policy.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{Capability, Platform};
use crate::MusicProvider;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProviderChoice {
    pub enabled: bool,
    /// Smaller values precede unranked providers; ties retain existing order.
    pub priority: Option<u8>,
}

impl Default for ProviderChoice {
    fn default() -> Self {
        Self {
            enabled: true,
            priority: None,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
enum AssistedProvider {
    #[serde(rename = "spotidownloader")]
    SpotiDownloader,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(untagged)]
enum PolicyKey {
    Standard(MusicProvider),
    Assisted(AssistedProvider),
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ProviderPolicy(BTreeMap<PolicyKey, ProviderChoice>);

impl ProviderPolicy {
    pub fn unavailable() -> Self {
        Self(
            super::REGISTRY
                .iter()
                .filter_map(|provider| provider.source)
                .map(|provider| {
                    (
                        PolicyKey::Standard(provider),
                        ProviderChoice {
                            enabled: false,
                            priority: None,
                        },
                    )
                })
                .collect(),
        )
    }

    pub fn enabled(&self, provider: MusicProvider) -> bool {
        self.0
            .get(&PolicyKey::Standard(provider))
            .is_none_or(|choice| choice.enabled)
    }

    pub fn spotidownloader(&self) -> Option<ProviderChoice> {
        self.0
            .get(&PolicyKey::Assisted(AssistedProvider::SpotiDownloader))
            .copied()
    }

    pub(crate) fn search_enabled(&self, provider: MusicProvider) -> bool {
        let definition = provider.definition();
        self.enabled(provider)
            && definition.default_automatic
            && definition.supports(Platform::Windows, Capability::Search)
    }

    pub fn priority(&self, provider: MusicProvider) -> u16 {
        self.0
            .get(&PolicyKey::Standard(provider))
            .and_then(|choice| choice.priority)
            .map_or(256, u16::from)
    }

    pub fn order<T>(&self, items: &mut Vec<T>, provider: impl Fn(&T) -> MusicProvider) {
        items.retain(|item| self.enabled(provider(item)));
        items.sort_by_key(|item| self.priority(provider(item)));
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct DeviceSourcePolicies {
    pub playback: ProviderPolicy,
    pub download: ProviderPolicy,
}

impl DeviceSourcePolicies {
    pub fn unavailable() -> Self {
        Self {
            playback: ProviderPolicy::unavailable(),
            download: ProviderPolicy::unavailable(),
        }
    }
}

/// Storage only attempts server-supplied descriptors, never client searches.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageSourcePolicy {
    pub descriptors: ProviderPolicy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn policies_are_independent_and_legacy_descriptors_remain_usable() {
        let config: DeviceSourcePolicies = serde_json::from_str(
            r#"{"playback":{"soundcloud":{"enabled":false}},"download":{"youtube":{"priority":1}}}"#,
        )
        .unwrap();
        assert!(!config.playback.enabled(MusicProvider::Soundcloud));
        assert!(config.download.enabled(MusicProvider::Soundcloud));
        assert_eq!(config.download.priority(MusicProvider::Youtube), 1);
        assert!(config.playback.enabled(MusicProvider::HitmosFm));
        assert_eq!(config.download.spotidownloader(), None);
        let manual: DeviceSourcePolicies = serde_json::from_str(
            r#"{"download":{"spotidownloader":{"enabled":true,"priority":2},"youtube":{"priority":1}}}"#
        ).unwrap();
        assert_eq!(
            manual.download.spotidownloader(),
            Some(ProviderChoice {
                enabled: true,
                priority: Some(2)
            })
        );
        assert_eq!(
            serde_json::to_value(&manual).unwrap()["download"]["spotidownloader"]["priority"],
            2
        );
        assert!(!config.playback.search_enabled(MusicProvider::HitmosFm));
        assert!(StorageSourcePolicy::default()
            .descriptors
            .enabled(MusicProvider::Soundcloud));
    }
}

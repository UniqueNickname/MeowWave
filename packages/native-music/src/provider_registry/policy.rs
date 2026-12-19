//! Profile/device choices and separate node-level descriptor policy.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    central::{SourceOperation, SourceSnapshot},
    Capability, Platform,
};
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

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(transparent)]
pub struct ProviderPolicy(BTreeMap<MusicProvider, ProviderChoice>);

impl ProviderPolicy {
    pub fn unavailable() -> Self {
        Self(
            super::REGISTRY
                .iter()
                .filter_map(|provider| provider.source)
                .map(|provider| {
                    (
                        provider,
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
        self.0.get(&provider).is_none_or(|choice| choice.enabled)
    }

    pub(crate) fn search_enabled(&self, provider: MusicProvider) -> bool {
        let definition = provider.definition();
        self.enabled(provider)
            && definition.default_automatic
            && definition.supports(Platform::Windows, Capability::Search)
    }

    pub fn priority(&self, provider: MusicProvider) -> u16 {
        self.0
            .get(&provider)
            .and_then(|choice| choice.priority)
            .map_or(256, u16::from)
    }

    /// Apply live server admission without rewriting the stored local settings.
    /// Global priority wins; local priority only breaks a global tie. Equal
    /// ranks still preserve each caller's existing provider order.
    pub fn intersect(&self, snapshot: &SourceSnapshot, operation: SourceOperation) -> Self {
        let mut allowed = Vec::new();
        let mut effective = Self::unavailable();
        for provider in super::REGISTRY.iter().filter_map(|p| p.source) {
            if self.enabled(provider) {
                if let Some(rule) = snapshot
                    .rule(operation, provider.into())
                    .filter(|r| r.enabled)
                {
                    allowed.push(((rule.priority, self.priority(provider)), provider));
                }
            }
        }
        allowed.sort_by_key(|(ranks, _)| *ranks);
        let mut previous = None;
        let mut rank = 0_u8;
        for (ranks, provider) in allowed {
            if previous.is_some_and(|last| last != ranks) {
                rank = rank.saturating_add(1);
            }
            effective.0.insert(
                provider,
                ProviderChoice {
                    enabled: true,
                    priority: Some(rank),
                },
            );
            previous = Some(ranks);
        }
        effective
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
    pub fn intersect(&self, snapshot: &SourceSnapshot) -> Self {
        Self {
            playback: self.playback.intersect(snapshot, SourceOperation::Playback),
            download: self.download.intersect(snapshot, SourceOperation::Download),
        }
    }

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
    fn server_gate_wins_and_local_disablement_is_preserved() {
        use crate::provider_registry::central::{SourceId, SourceRule};
        use SourceOperation::{Download, Playback};
        let local: ProviderPolicy =
            serde_json::from_str(r#"{"youtube":{"priority":1},"hitmos_fm":{"enabled":false}}"#)
                .unwrap();
        let snapshot = SourceSnapshot {
            version: 1,
            rules: vec![
                SourceRule {
                    source: SourceId::Youtube,
                    operation: Download,
                    enabled: true,
                    priority: 9,
                },
                SourceRule {
                    source: SourceId::Soundcloud,
                    operation: Download,
                    enabled: true,
                    priority: 1,
                },
                SourceRule {
                    source: SourceId::HitmosFm,
                    operation: Download,
                    enabled: true,
                    priority: 0,
                },
                SourceRule {
                    source: SourceId::Youtube,
                    operation: Playback,
                    enabled: false,
                    priority: 0,
                },
            ],
        };
        let mut providers = vec![
            MusicProvider::Youtube,
            MusicProvider::Soundcloud,
            MusicProvider::HitmosFm,
        ];
        local
            .intersect(&snapshot, Download)
            .order(&mut providers, |p| *p);
        assert_eq!(
            providers,
            vec![MusicProvider::Soundcloud, MusicProvider::Youtube]
        );
        assert!(!local
            .intersect(&snapshot, Playback)
            .enabled(MusicProvider::Youtube));
        assert!(!local
            .intersect(&SourceSnapshot::unavailable(), Download)
            .enabled(MusicProvider::Youtube));
        assert!(local.enabled(MusicProvider::Youtube));
    }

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
        assert!(!config.playback.search_enabled(MusicProvider::HitmosFm));
        assert!(StorageSourcePolicy::default()
            .descriptors
            .enabled(MusicProvider::Soundcloud));
    }
}

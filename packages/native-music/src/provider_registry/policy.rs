//! Profile/device choices and separate node-level descriptor policy.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::{
    central::{definitions, resolve, SourceOperation, SourceSnapshot},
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
pub struct ProviderPolicy(
    #[serde(deserialize_with = "read_choices")] BTreeMap<MusicProvider, ProviderChoice>,
    // Diagnostic context is never persisted to device settings.
    #[serde(skip)] BTreeMap<MusicProvider, SkipReason>,
);

// Old experimental settings must not prevent reading choices for active sources.
fn read_choices<'de, D: serde::Deserializer<'de>>(
    input: D,
) -> Result<BTreeMap<MusicProvider, ProviderChoice>, D::Error> {
    let mut legacy = BTreeMap::<String, ProviderChoice>::deserialize(input)?;
    legacy.remove("khinsider");
    legacy
        .into_iter()
        .map(|(name, choice)| {
            MusicProvider::from_name(&name)
                .map(|provider| (provider, choice))
                .ok_or_else(|| serde::de::Error::custom("unknown audio provider"))
        })
        .collect()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SkipReason {
    LocalDisabled,
    LocalUnavailable,
    CentralDisabled,
    CentralUnavailable,
    MissingRule,
    ManualOnly,
    UnsupportedOperation,
    InvalidTarget,
    SourceSelected,
    Canceled,
    NotPlanned,
}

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
            super::REGISTRY
                .iter()
                .filter_map(|p| p.source)
                .map(|source| (source, SkipReason::LocalUnavailable))
                .collect(),
        )
    }

    pub fn enabled(&self, provider: MusicProvider) -> bool {
        self.0.get(&provider).is_none_or(|choice| choice.enabled)
    }

    pub fn disabled_reason(&self, provider: MusicProvider) -> Option<SkipReason> {
        (!self.enabled(provider)).then(|| {
            self.1
                .get(&provider)
                .copied()
                .unwrap_or(SkipReason::LocalDisabled)
        })
    }

    pub fn search_skip(
        &self,
        provider: MusicProvider,
        operation: SourceOperation,
    ) -> Option<SkipReason> {
        if let Some(reason) = self.disabled_reason(provider) {
            return Some(reason);
        }
        let definition = provider.definition();
        if !definition.default_automatic {
            return Some(SkipReason::ManualOnly);
        }
        let capability = match operation {
            SourceOperation::Download => Capability::Download,
            SourceOperation::Playback => Capability::Stream,
            _ => return Some(SkipReason::UnsupportedOperation),
        };
        if !definition.supports(Platform::Windows, Capability::Search)
            || !definition.supports(Platform::Windows, capability)
        {
            return Some(SkipReason::UnsupportedOperation);
        }
        None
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
        if snapshot.version > 0 {
            crate::hitmos_policy::install(snapshot.hitmos_mirrors.as_deref());
        }
        let mut effective = Self::unavailable();
        for provider in super::REGISTRY.iter().filter_map(|p| p.source) {
            let reason = if let Some(reason) = self.disabled_reason(provider) {
                reason
            } else if snapshot.version <= 0 {
                SkipReason::CentralUnavailable
            } else if let Some(rule) = snapshot.rule(operation, provider.into()) {
                if rule.enabled {
                    allowed.push(((rule.priority, self.priority(provider)), provider));
                    effective.1.remove(&provider);
                    continue;
                }
                SkipReason::CentralDisabled
            } else {
                SkipReason::MissingRule
            };
            effective.1.insert(provider, reason);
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

    /// A shared job may narrow admission and prioritize its own ordered sources.
    /// A preference can never restore a provider denied by the intersected policy.
    pub fn restrict_ordered(mut self, ordered: &[MusicProvider]) -> Self {
        for provider in super::REGISTRY.iter().filter_map(|p| p.source) {
            if !self.enabled(provider) {
                continue;
            }
            let rank = ordered.iter().position(|choice| *choice == provider);
            self.0.insert(
                provider,
                ProviderChoice {
                    enabled: rank.is_some(),
                    priority: rank.and_then(|rank| u8::try_from(rank).ok()),
                },
            );
            if rank.is_none() {
                self.1.insert(provider, SkipReason::LocalDisabled);
            }
        }
        self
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
    /// Seed a device with no saved choices from the same built-in audio rules as
    /// a fresh server. Live server admission is still enforced by `intersect`.
    pub fn factory_defaults() -> Self {
        let defaults = resolve(1, &[], &definitions(), |_, _| true);
        let for_operation = |operation, capability| {
            let choices = super::REGISTRY
                .iter()
                .filter(|provider| provider.supports(Platform::Windows, capability))
                .filter_map(|provider| {
                    let source = provider.source?;
                    let rule = defaults.rule(operation, source.into())?;
                    Some((
                        source,
                        ProviderChoice {
                            enabled: rule.enabled,
                            priority: Some(rule.priority),
                        },
                    ))
                })
                .collect();
            ProviderPolicy(choices, BTreeMap::new())
        };
        Self {
            playback: for_operation(SourceOperation::Playback, Capability::Stream),
            download: for_operation(SourceOperation::Download, Capability::Download),
        }
    }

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

/// Local Storage policy applies to known and independently discovered descriptors.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct StorageSourcePolicy {
    pub descriptors: ProviderPolicy,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn factory_audio_defaults_match_fresh_server_for_device_sources() {
        let device = DeviceSourcePolicies::factory_defaults();
        let server = resolve(1, &[], &definitions(), |_, _| true);
        for (operation, capability, local) in [
            (
                SourceOperation::Playback,
                Capability::Stream,
                &device.playback,
            ),
            (
                SourceOperation::Download,
                Capability::Download,
                &device.download,
            ),
        ] {
            let mut supported: Vec<_> = super::super::REGISTRY
                .iter()
                .filter(|provider| provider.supports(Platform::Windows, capability))
                .filter_map(|provider| provider.source)
                .collect();
            assert_eq!(
                supported.len(),
                if operation == SourceOperation::Download {
                    7
                } else {
                    5
                }
            ); // Manual VK is not a device audio choice.
            let mut expected = supported.clone();
            expected
                .sort_by_key(|source| server.rule(operation, (*source).into()).unwrap().priority);
            expected.retain(|source| server.allows(operation, (*source).into()));
            for source in &supported {
                let rule = server.rule(operation, (*source).into()).unwrap();
                assert_eq!(local.enabled(*source), rule.enabled);
                assert_eq!(local.priority(*source), u16::from(rule.priority));
            }
            local.order(&mut supported, |source| *source);
            assert_eq!(supported, expected);
        }
    }

    #[test]
    fn ordered_job_preferences_never_restore_denied_providers() {
        use crate::provider_registry::central::{SourceId, SourceRule};
        use MusicProvider::{Bandcamp, Netease, Soundcloud, Youtube};
        let central = SourceSnapshot {
            hitmos_mirrors: None,
            version: 1,
            rules: vec![
                SourceRule {
                    source: SourceId::Youtube,
                    operation: SourceOperation::Download,
                    enabled: true,
                    priority: 0,
                },
                SourceRule {
                    source: SourceId::Soundcloud,
                    operation: SourceOperation::Download,
                    enabled: true,
                    priority: 1,
                },
                SourceRule {
                    source: SourceId::Bandcamp,
                    operation: SourceOperation::Download,
                    enabled: false,
                    priority: 0,
                },
                SourceRule {
                    source: SourceId::Netease,
                    operation: SourceOperation::Download,
                    enabled: true,
                    priority: 0,
                },
            ],
        };
        let effective = ProviderPolicy::default()
            .intersect(&central, SourceOperation::Download)
            .restrict_ordered(&[Bandcamp, Soundcloud, Youtube]);
        let mut providers = vec![Youtube, Bandcamp, Netease, Soundcloud];
        effective.order(&mut providers, |p| *p);
        assert_eq!(providers, vec![Soundcloud, Youtube]);
        let mut providers = vec![Youtube, Soundcloud];
        effective
            .restrict_ordered(&[])
            .order(&mut providers, |p| *p);
        assert!(providers.is_empty());
    }

    #[test]
    fn retired_audio_choice_does_not_discard_active_preferences() {
        let local: ProviderPolicy = serde_json::from_str(
            r#"{"khinsider":{"enabled":true},"youtube":{"enabled":false},"netease":{"priority":4}}"#,
        ).unwrap();
        assert!(!local.enabled(MusicProvider::Youtube));
        assert_eq!(local.priority(MusicProvider::Netease), 4);
        let saved = serde_json::to_string(&local).unwrap();
        assert!(!saved.contains("khinsider"));
    }

    #[test]
    fn server_gate_wins_and_local_disablement_is_preserved() {
        use crate::provider_registry::central::{SourceId, SourceRule};
        use SourceOperation::{Download, Playback};
        let local: ProviderPolicy =
            serde_json::from_str(r#"{"youtube":{"priority":1},"hitmos_fm":{"enabled":false}}"#)
                .unwrap();
        let snapshot = SourceSnapshot {
            hitmos_mirrors: None,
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
        assert_eq!(
            config
                .playback
                .search_skip(MusicProvider::HitmosFm, SourceOperation::Playback),
            None
        );
        assert!(StorageSourcePolicy::default()
            .descriptors
            .enabled(MusicProvider::Soundcloud));
    }
}

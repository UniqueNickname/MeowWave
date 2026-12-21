//! Versioned server policy for network sources. It is not transport admission:
//! declared destinations and existing adapter restrictions still apply.
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

use super::{Capability, Platform, ProviderId, REGISTRY};

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceId {
    Musicbrainz,
    Deezer,
    Itunes,
    YandexMusic,
    CoverArtArchive,
    Lrclib,
    LrcRed,
    Youtube,
    Soundcloud,
    HitmosFm,
    VkMusic,
    Bandcamp,
    Netease,
    Monochrome,
    Khinsider,
}

impl From<crate::MusicProvider> for SourceId {
    fn from(provider: crate::MusicProvider) -> Self {
        match provider {
            crate::MusicProvider::Youtube => Self::Youtube,
            crate::MusicProvider::Soundcloud => Self::Soundcloud,
            crate::MusicProvider::HitmosFm => Self::HitmosFm,
            crate::MusicProvider::Bandcamp => Self::Bandcamp,
            crate::MusicProvider::Netease => Self::Netease,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceOperation {
    Metadata,
    Artwork,
    Playback,
    Download,
    Lyrics,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SourceSurface {
    Server,
    Windows,
    Storage,
    Android,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Admission {
    pub operation: SourceOperation,
    pub surface: SourceSurface,
}

#[derive(Clone, Debug, Serialize)]
pub struct SourceDefinition {
    pub id: SourceId,
    pub admissions: Vec<Admission>,
    pub declared_domains: Vec<&'static str>,
}

pub fn definitions() -> Vec<SourceDefinition> {
    use SourceOperation::*;
    use SourceSurface::*;
    let mut result = vec![
        entry(
            SourceId::Musicbrainz,
            &[(Metadata, Server)],
            &["musicbrainz.org"],
        ),
        entry(
            SourceId::Deezer,
            &[
                (Metadata, Server),
                (Artwork, Server),
                (Artwork, Windows),
                (Metadata, Storage),
                (Artwork, Storage),
            ],
            &[
                "api.deezer.com",
                "cdn-images.dzcdn.net",
                "e-cdns-images.dzcdn.net",
            ],
        ),
        entry(
            SourceId::Itunes,
            &[(Metadata, Server)],
            &["itunes.apple.com"],
        ),
        entry(
            SourceId::YandexMusic,
            &[(Metadata, Server)],
            &["api.music.yandex.net"],
        ),
        entry(
            SourceId::CoverArtArchive,
            &[(Artwork, Server), (Artwork, Storage)],
            &["coverartarchive.org", "archive.org", "*.archive.org"],
        ),
        entry(
            SourceId::Monochrome,
            &[(Metadata, Server), (Artwork, Server), (Artwork, Windows)],
            &[crate::monochrome_artwork::HOST],
        ),
        entry(
            SourceId::Lrclib,
            &[(Lyrics, Windows), (Lyrics, Storage)],
            &["lrclib.net"],
        ),
        entry(SourceId::LrcRed, &[(Lyrics, Windows)], &["lrc.red"]),
    ];
    for provider in REGISTRY {
        let id = match provider.id {
            ProviderId::Youtube => SourceId::Youtube,
            ProviderId::Soundcloud => SourceId::Soundcloud,
            ProviderId::HitmosFm => SourceId::HitmosFm,
            ProviderId::VkMusic => SourceId::VkMusic,
            ProviderId::Bandcamp => SourceId::Bandcamp,
            ProviderId::Netease => SourceId::Netease,
            ProviderId::Khinsider => continue,
        };
        let mut admissions = Vec::new();
        for (platform, surface) in [
            (Platform::Windows, Windows),
            (Platform::Storage, Storage),
            (Platform::Android, Android),
        ] {
            for (capability, operation) in [
                (Capability::Stream, Playback),
                (Capability::Download, Download),
            ] {
                if provider.supports(platform, capability) {
                    admissions.push(Admission { operation, surface });
                }
            }
        }
        if matches!(
            id,
            SourceId::Youtube | SourceId::Bandcamp | SourceId::Netease
        ) {
            admissions.push(Admission {
                operation: Metadata,
                surface: Server,
            });
        }
        if matches!(id, SourceId::Bandcamp | SourceId::Netease) {
            admissions.extend([
                Admission {
                    operation: Artwork,
                    surface: Server,
                },
                Admission {
                    operation: Artwork,
                    surface: Windows,
                },
            ]);
        }
        result.push(SourceDefinition {
            id,
            admissions,
            declared_domains: provider
                .declared_domains
                .iter()
                .map(|d| d.pattern)
                .collect(),
        });
    }
    result.push(entry(
        SourceId::Khinsider,
        &[(Metadata, Server), (Artwork, Server), (Artwork, Windows)],
        &[
            crate::khinsider::HOST,
            "*.vgmsite.com",
            "*.vgmtreasurechest.com",
        ],
    ));
    result
}

fn entry(
    id: SourceId,
    pairs: &[(SourceOperation, SourceSurface)],
    domains: &[&'static str],
) -> SourceDefinition {
    SourceDefinition {
        id,
        admissions: pairs
            .iter()
            .map(|&(operation, surface)| Admission { operation, surface })
            .collect(),
        declared_domains: domains.to_vec(),
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceRule {
    pub operation: SourceOperation,
    pub source: SourceId,
    pub enabled: bool,
    pub priority: u8,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum InvalidRules {
    Duplicate,
    Unsupported,
    InvalidPriority,
}

pub fn validate_rules(
    rules: &[SourceRule],
    definitions: &[SourceDefinition],
) -> Result<(), InvalidRules> {
    let mut pairs = BTreeSet::new();
    for rule in rules {
        if rule.priority > 100 {
            return Err(InvalidRules::InvalidPriority);
        }
        if !pairs.insert((rule.operation, rule.source)) {
            return Err(InvalidRules::Duplicate);
        }
        if !definitions.iter().any(|definition| {
            definition.id == rule.source
                && definition
                    .admissions
                    .iter()
                    .any(|a| a.operation == rule.operation)
        }) {
            return Err(InvalidRules::Unsupported);
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct SourceSnapshot {
    pub version: i64,
    pub rules: Vec<SourceRule>,
}

impl SourceSnapshot {
    pub fn unavailable() -> Self {
        Self {
            version: 0,
            rules: Vec::new(),
        }
    }

    /// Missing data is denied. Clients must never substitute a local default
    /// for the server answer or use an old snapshot as permission for new work.
    pub fn allows(&self, operation: SourceOperation, source: SourceId) -> bool {
        self.rule(operation, source)
            .is_some_and(|rule| rule.enabled)
    }

    pub fn rule(&self, operation: SourceOperation, source: SourceId) -> Option<SourceRule> {
        (self.version > 0)
            .then(|| {
                self.rules
                    .iter()
                    .find(|r| r.operation == operation && r.source == source)
                    .copied()
            })
            .flatten()
    }
}

mod priorities;
use priorities::default_order;

pub fn resolve(
    version: i64,
    stored: &[SourceRule],
    definitions: &[SourceDefinition],
    provisioned: impl Fn(SourceOperation, SourceId) -> bool,
) -> SourceSnapshot {
    let configured: BTreeSet<_> = stored.iter().map(|rule| rule.operation).collect();
    let mut rules = Vec::new();
    for definition in definitions {
        let operations: BTreeSet<_> = definition.admissions.iter().map(|a| a.operation).collect();
        for operation in operations {
            let rule = stored
                .iter()
                .find(|r| r.operation == operation && r.source == definition.id)
                .copied()
                .unwrap_or(SourceRule {
                    operation,
                    source: definition.id,
                    enabled: definition.id != SourceId::LrcRed,
                    // A partially saved section keeps its previous fallback
                    // order. Only a section without saved rules gets the new ranks.
                    priority: if configured.contains(&operation) {
                        100
                    } else {
                        default_order(operation)
                            .iter()
                            .position(|source| *source == definition.id)
                            .map_or(100, |index| index as u8)
                    },
                });
            rules.push(SourceRule {
                enabled: rule.enabled && provisioned(operation, definition.id),
                ..rule
            });
        }
    }
    SourceSnapshot { version, rules }
}

#[cfg(test)]
mod tests {
    use super::*;
    use SourceOperation::*;

    fn rule(operation: SourceOperation, source: SourceId, enabled: bool) -> SourceRule {
        SourceRule {
            operation,
            source,
            enabled,
            priority: 1,
        }
    }

    #[test]
    fn kugou_is_not_an_admissible_lyrics_source() {
        // Verified archive/API rights are required before adding this source.
        // A policy document cannot authorize an unregistered provider.
        let rule = r#"{"operation":"lyrics","source":"kugou","enabled":true,"priority":1}"#;
        assert!(serde_json::from_str::<SourceRule>(rule).is_err());
    }

    #[test]
    fn rejects_duplicate_unknown_pair_and_invalid_priority() {
        let definitions = definitions();
        let deezer = rule(Artwork, SourceId::Deezer, false);
        assert_eq!(
            validate_rules(&[deezer, deezer], &definitions),
            Err(InvalidRules::Duplicate)
        );
        assert_eq!(
            validate_rules(&[rule(Download, SourceId::Deezer, true)], &definitions),
            Err(InvalidRules::Unsupported)
        );
        assert_eq!(
            validate_rules(
                &[SourceRule {
                    priority: 101,
                    ..deezer
                }],
                &definitions
            ),
            Err(InvalidRules::InvalidPriority)
        );
    }

    #[test]
    fn bandcamp_defaults_to_enabled_and_separates_playback_from_download() {
        let registry = definitions();
        let defaults = resolve(1, &[], &registry, |_, _| true);
        assert!(defaults.allows(Playback, SourceId::Bandcamp));
        assert!(defaults.allows(Download, SourceId::Bandcamp));
        assert_eq!(
            validate_rules(&[rule(Download, SourceId::Bandcamp, true)], &registry),
            Ok(())
        );
        assert_eq!(
            validate_rules(&[rule(Artwork, SourceId::Bandcamp, true)], &registry),
            Ok(())
        );
        assert!(defaults.allows(Metadata, SourceId::Bandcamp));
        assert!(defaults.allows(Artwork, SourceId::Bandcamp));
        let audio_only = resolve(
            2,
            &[rule(Metadata, SourceId::Bandcamp, false)],
            &registry,
            |_, _| true,
        );
        assert!(!audio_only.allows(Metadata, SourceId::Bandcamp));
        assert!(audio_only.allows(Artwork, SourceId::Bandcamp));
        assert!(audio_only.allows(Playback, SourceId::Bandcamp));
        assert!(audio_only.allows(Download, SourceId::Bandcamp));
        let playback_only = resolve(
            2,
            &[rule(Download, SourceId::Bandcamp, false)],
            &registry,
            |_, _| true,
        );
        assert!(playback_only.allows(Playback, SourceId::Bandcamp));
        assert!(!playback_only.allows(Download, SourceId::Bandcamp));
        assert!(crate::source_resolution::descriptor_provider("bandcamp", "artist/song").is_none());
    }

    #[test]
    fn monochrome_is_admitted_only_for_public_catalogue_and_artwork() {
        let registry = definitions();
        let default = resolve(1, &[], &registry, |_, _| true);
        assert!(default.allows(Metadata, SourceId::Monochrome));
        assert!(default.allows(Artwork, SourceId::Monochrome));
        for denied in [Playback, Download, Lyrics] {
            assert!(!default.allows(denied, SourceId::Monochrome));
            assert_eq!(
                validate_rules(&[rule(denied, SourceId::Monochrome, true)], &registry),
                Err(InvalidRules::Unsupported),
            );
        }
    }

    #[test]
    fn khinsider_is_catalog_only_and_artwork_remains_independent() {
        let registry = definitions();
        let default = resolve(1, &[], &registry, |_, _| true);
        for operation in [Metadata, Artwork] {
            assert!(default.allows(operation, SourceId::Khinsider));
        }
        for operation in [Playback, Download, Lyrics] {
            assert!(!default.allows(operation, SourceId::Khinsider));
            assert_eq!(
                validate_rules(&[rule(operation, SourceId::Khinsider, true)], &registry),
                Err(InvalidRules::Unsupported),
            );
        }
        assert!(crate::MusicProvider::from_name("khinsider").is_none());
        assert!(
            crate::source_resolution::descriptor_provider("khinsider", "score/song.mp3").is_none()
        );
        let changed = resolve(
            2,
            &[rule(Metadata, SourceId::Khinsider, false)],
            &registry,
            |_, _| true,
        );
        assert!(!changed.allows(Playback, SourceId::Khinsider));
        assert!(changed.allows(Artwork, SourceId::Khinsider));
        assert!(!changed.allows(Download, SourceId::Khinsider));
        assert!(!changed.allows(Metadata, SourceId::Khinsider));
    }

    #[test]
    fn netease_metadata_and_audio_have_independent_default_rules() {
        let registry = definitions();
        let default = resolve(1, &[], &registry, |_, _| true);
        assert!(default.allows(Metadata, SourceId::Netease));
        assert!(default.allows(Artwork, SourceId::Netease));
        assert!(default.allows(Playback, SourceId::Netease));
        assert!(default.allows(Download, SourceId::Netease));
        let changed = resolve(
            2,
            &[rule(Download, SourceId::Netease, false)],
            &registry,
            |_, _| true,
        );
        assert!(changed.allows(Playback, SourceId::Netease));
        assert!(!changed.allows(Download, SourceId::Netease));
        assert_eq!(
            validate_rules(&[rule(Metadata, SourceId::Netease, true)], &registry),
            Ok(())
        );
        assert_eq!(
            crate::source_resolution::descriptor_provider("netease", "12345678"),
            Some(crate::MusicProvider::Netease)
        );
    }

    #[test]
    fn policy_intersects_admission_and_keeps_operations_independent() {
        let d = definitions();
        let snapshot = resolve(
            2,
            &[
                rule(Artwork, SourceId::Deezer, false),
                rule(Playback, SourceId::Youtube, true),
            ],
            &d,
            |op, id| (op, id) != (Playback, SourceId::Youtube),
        );
        assert!(snapshot.rule(Metadata, SourceId::Deezer).unwrap().enabled);
        assert!(!snapshot.rule(Artwork, SourceId::Deezer).unwrap().enabled);
        assert!(!snapshot.rule(Playback, SourceId::Youtube).unwrap().enabled);
        assert!(snapshot.rule(Download, SourceId::Youtube).unwrap().enabled);
        assert!(snapshot.rule(Download, SourceId::Deezer).is_none());
        assert!(SourceSnapshot::unavailable()
            .rule(Download, SourceId::Youtube)
            .is_none());
        assert!(d.iter().all(|a| a
            .admissions
            .iter()
            .all(|g| g.surface != SourceSurface::Android)));
    }
}

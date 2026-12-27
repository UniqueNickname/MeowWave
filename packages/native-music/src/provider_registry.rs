//! Audio capabilities and declared endpoints. Metadata and lyrics live elsewhere.
use serde::{Deserialize, Serialize};

use crate::{MusicProvider, MusicSearchProvider};
pub mod central;
pub mod diagnostics;
pub mod policy;

#[derive(Clone, Copy, Debug, Deserialize, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderId {
    Youtube,
    Soundcloud,
    HitmosFm,
    VkMusic,
    Bandcamp,
    Netease,
    Flacora,
    Monochrome,
    // Kept only to read provenance for previously acquired files.
    Khinsider,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Platform {
    Windows,
    Storage,
    Android,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Capability {
    Search,
    Stream,
    Download,
    Manual,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Runtime {
    Native,
    YtDlp,
    Browser,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainRole {
    Search,
    Descriptor,
    Media,
    ManualApi,
    Connectivity,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DomainAdmission {
    ExistingTarget,
    ExistingRestrictedPattern,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct DeclaredDomain {
    pub pattern: &'static str,
    pub role: DomainRole,
    pub admission: DomainAdmission,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ObservationCoverage {
    Partial,
    Unknown,
}

#[derive(Clone, Copy, Debug, Serialize)]
pub struct Provider {
    pub id: ProviderId,
    pub display_key: &'static str,
    pub source: Option<MusicProvider>,
    pub search_surfaces: &'static [MusicSearchProvider],
    pub runtime: Runtime,
    pub windows: &'static [Capability],
    pub storage: &'static [Capability],
    pub android: &'static [Capability],
    pub declared_domains: &'static [DeclaredDomain],
    pub observation_coverage: ObservationCoverage,
    pub default_automatic: bool,
    /// Fixed HTTPS origin for an explicit connection check; never a user URL.
    #[serde(skip)]
    pub check_host: Option<&'static str>,
}

impl Provider {
    pub fn supports(&self, platform: Platform, capability: Capability) -> bool {
        let capabilities = match platform {
            Platform::Windows => self.windows,
            Platform::Storage => self.storage,
            Platform::Android => self.android,
        };
        capabilities.contains(&capability)
    }
}

const fn target(pattern: &'static str, role: DomainRole) -> DeclaredDomain {
    DeclaredDomain {
        pattern,
        role,
        admission: DomainAdmission::ExistingTarget,
    }
}

const fn restricted(pattern: &'static str) -> DeclaredDomain {
    DeclaredDomain {
        pattern,
        role: DomainRole::Media,
        admission: DomainAdmission::ExistingRestrictedPattern,
    }
}

pub(crate) const HITMOS_MIRRORS: [&str; 3] = ["hitmos.fm", "hitmos.pro", "hitmo.net"];
pub(crate) const HITMOS_PAGE_HOST: &str = "rus.hitmos.fm";
pub(crate) const HITMOS_REDIRECT_HOSTS: [&str; 2] = ["ru.hitmoxx.com", "music.hitmo.net"];
pub(crate) const HITMOS_MEDIA_HOSTS: [(&str, &str, &str); 3] = [
    ("dw", ".hitmos.fm", "dw{1–3 digits}.hitmos.fm"),
    ("dwc", ".hitmos.fm", "dwc{1–3 digits}.hitmos.fm"),
    (
        "cdn",
        ".deliciousoranges.com",
        "cdn{1–3 digits}.deliciousoranges.com",
    ),
];

pub const VK_MANUAL_API_HOST: &str = "api.crawlora.net";
pub const VK_MEDIA_DOMAINS: [&str; 4] =
    ["vkuseraudio.net", "userapi.com", "vkuser.net", "okcdn.ru"];

pub fn vk_media_host(host: &str) -> bool {
    VK_MEDIA_DOMAINS.into_iter().any(|domain| {
        host == domain
            || host
                .strip_suffix(domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
    })
}

pub const CATALOG_INITIAL_SEARCH: [MusicSearchProvider; 4] = [
    MusicSearchProvider::Soundcloud,
    MusicSearchProvider::HitmosFm,
    MusicSearchProvider::YoutubeMusic,
    MusicSearchProvider::Youtube,
];

pub static REGISTRY: &[Provider] = &[
    Provider {
        id: ProviderId::Youtube,
        display_key: "youtube",
        source: Some(MusicProvider::Youtube),
        search_surfaces: &[
            MusicSearchProvider::Youtube,
            MusicSearchProvider::YoutubeMusic,
            MusicSearchProvider::YoutubeMusicAlbum,
        ],
        runtime: Runtime::YtDlp,
        windows: &[
            Capability::Search,
            Capability::Stream,
            Capability::Download,
            Capability::Manual,
        ],
        storage: &[Capability::Search, Capability::Download],
        android: &[],
        declared_domains: &[
            target("music.youtube.com", DomainRole::Search),
            target("www.youtube.com", DomainRole::Descriptor),
        ],
        observation_coverage: ObservationCoverage::Unknown,
        default_automatic: true,
        check_host: Some("www.youtube.com"),
    },
    Provider {
        id: ProviderId::Soundcloud,
        display_key: "soundcloud",
        source: Some(MusicProvider::Soundcloud),
        search_surfaces: &[MusicSearchProvider::Soundcloud],
        runtime: Runtime::YtDlp,
        windows: &[Capability::Search, Capability::Stream, Capability::Download],
        storage: &[Capability::Search, Capability::Download],
        android: &[],
        declared_domains: &[target("api.soundcloud.com", DomainRole::Descriptor)],
        observation_coverage: ObservationCoverage::Unknown,
        default_automatic: true,
        check_host: Some("api.soundcloud.com"),
    },
    Provider {
        id: ProviderId::HitmosFm,
        display_key: "hitmos_fm",
        source: Some(MusicProvider::HitmosFm),
        search_surfaces: &[MusicSearchProvider::HitmosFm],
        runtime: Runtime::Native,
        windows: &[Capability::Search, Capability::Stream, Capability::Download],
        storage: &[Capability::Search, Capability::Download],
        android: &[],
        declared_domains: &[
            target(HITMOS_MIRRORS[0], DomainRole::Search),
            target(HITMOS_MIRRORS[1], DomainRole::Search),
            target(HITMOS_MIRRORS[2], DomainRole::Search),
            target(HITMOS_PAGE_HOST, DomainRole::Search),
            target(HITMOS_REDIRECT_HOSTS[0], DomainRole::Search),
            target(HITMOS_REDIRECT_HOSTS[1], DomainRole::Search),
            restricted(HITMOS_MEDIA_HOSTS[0].2),
            restricted(HITMOS_MEDIA_HOSTS[1].2),
            restricted(HITMOS_MEDIA_HOSTS[2].2),
        ],
        observation_coverage: ObservationCoverage::Partial,
        default_automatic: true,
        check_host: Some(HITMOS_PAGE_HOST),
    },
    Provider {
        id: ProviderId::Bandcamp,
        display_key: "bandcamp",
        source: Some(MusicProvider::Bandcamp),
        search_surfaces: &[MusicSearchProvider::Bandcamp],
        runtime: Runtime::Native,
        windows: &[Capability::Search, Capability::Stream, Capability::Download],
        storage: &[Capability::Search, Capability::Download],
        android: &[],
        declared_domains: &[
            target("bandcamp.com", DomainRole::Search),
            target("*.bandcamp.com", DomainRole::Descriptor),
            target("t4.bcbits.com", DomainRole::Media),
            target("f4.bcbits.com", DomainRole::Media),
            target("t5.bcbits.com", DomainRole::Media),
            target("popplers{1–2 digits}.bandcamp.com", DomainRole::Descriptor),
            restricted("p{1–2 digits}.bcbits.com"),
        ],
        observation_coverage: ObservationCoverage::Partial,
        default_automatic: true,
        check_host: Some("bandcamp.com"),
    },
    Provider {
        id: ProviderId::Netease,
        display_key: "netease",
        source: Some(MusicProvider::Netease),
        search_surfaces: &[MusicSearchProvider::Netease],
        runtime: Runtime::YtDlp,
        windows: &[Capability::Search, Capability::Stream, Capability::Download],
        storage: &[Capability::Search, Capability::Download],
        android: &[],
        declared_domains: &[
            target("music.163.com", DomainRole::Search),
            target("music.163.com", DomainRole::Descriptor),
            restricted("*.music.126.net"),
        ],
        observation_coverage: ObservationCoverage::Partial,
        default_automatic: true,
        check_host: Some("music.163.com"),
    },
    Provider {
        id: ProviderId::Flacora,
        display_key: "flacora",
        source: Some(MusicProvider::Flacora),
        search_surfaces: &[MusicSearchProvider::Flacora],
        runtime: Runtime::Native,
        windows: &[Capability::Search, Capability::Download],
        storage: &[Capability::Search, Capability::Download],
        android: &[],
        declared_domains: &[
            target("api.deezer.com", DomainRole::Descriptor),
            target("tidal.com", DomainRole::Descriptor),
        ],
        observation_coverage: ObservationCoverage::Partial,
        default_automatic: true,
        check_host: None,
    },
    Provider {
        id: ProviderId::Monochrome,
        display_key: "monochrome",
        source: Some(MusicProvider::Monochrome),
        search_surfaces: &[MusicSearchProvider::Monochrome],
        runtime: Runtime::Native,
        windows: &[Capability::Search, Capability::Download],
        storage: &[Capability::Search, Capability::Download],
        android: &[],
        declared_domains: &[
            target(crate::monochrome::HOST, DomainRole::Search),
            target(crate::monochrome_artwork::HOST, DomainRole::Search),
        ],
        observation_coverage: ObservationCoverage::Partial,
        default_automatic: true,
        check_host: Some(crate::monochrome::HOST),
    },
    Provider {
        id: ProviderId::VkMusic,
        display_key: "vk_music",
        source: None,
        search_surfaces: &[],
        runtime: Runtime::Native,
        windows: &[Capability::Download, Capability::Manual],
        storage: &[],
        android: &[],
        declared_domains: &[
            target(VK_MANUAL_API_HOST, DomainRole::ManualApi),
            restricted(VK_MEDIA_DOMAINS[0]),
            restricted(VK_MEDIA_DOMAINS[1]),
            restricted(VK_MEDIA_DOMAINS[2]),
            restricted(VK_MEDIA_DOMAINS[3]),
        ],
        observation_coverage: ObservationCoverage::Partial,
        default_automatic: false,
        check_host: None,
    },
];

impl MusicProvider {
    pub fn definition(self) -> &'static Provider {
        // Match explicitly so a new persisted descriptor forces a registry update.
        let index = match self {
            Self::Youtube => 0,
            Self::Soundcloud => 1,
            Self::HitmosFm => 2,
            Self::Bandcamp => 3,
            Self::Netease => 4,
            Self::Flacora => 5,
            Self::Monochrome => 6,
        };
        &REGISTRY[index]
    }
}

impl MusicSearchProvider {
    pub fn definition(self) -> &'static Provider {
        self.source().definition()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn stable_descriptor_and_discovery_ids_have_one_definition() {
        let mut ids = HashSet::new();
        let mut surfaces = Vec::new();
        for provider in REGISTRY {
            assert!(ids.insert(provider.id));
            assert!(provider.android.is_empty());
            for surface in provider.search_surfaces {
                assert!(std::ptr::eq(surface.definition(), provider));
                assert!(!surfaces.contains(surface));
                surfaces.push(*surface);
            }
            if let Some(source) = provider.source {
                assert!(std::ptr::eq(source.definition(), provider));
                assert_eq!(MusicProvider::from_name(source.as_str()), Some(source));
                assert_eq!(serde_json::to_value(source).unwrap(), source.as_str());
                assert!(provider.supports(Platform::Storage, Capability::Download));
                if matches!(source, MusicProvider::Flacora | MusicProvider::Monochrome) {
                    assert!(provider.supports(Platform::Windows, Capability::Download));
                    assert!(!provider.supports(Platform::Windows, Capability::Stream));
                }
                assert!(provider.supports(Platform::Storage, Capability::Search));
            }
        }
        assert_eq!(surfaces.len(), 9);
        assert!(!ids.contains(&ProviderId::Khinsider));
        assert!(MusicProvider::HitmosFm.definition().default_automatic);
        assert!(REGISTRY[7].supports(Platform::Windows, Capability::Manual));
        assert!(!REGISTRY[7].supports(Platform::Storage, Capability::Manual));
    }

    #[test]
    fn flacora_is_a_storage_download_source_with_catalog_sha_descriptors() {
        use central::{definitions, resolve, SourceId, SourceOperation};
        let id = "a".repeat(64);
        assert!(crate::source_resolution::descriptor_provider("flacora", &id).is_some());
        assert!(crate::source_resolution::descriptor_provider("flacora", "12345").is_none());
        let default = resolve(1, &[], &definitions(), |_, _| true);
        assert!(default.allows(SourceOperation::Download, SourceId::Flacora));
        assert!(!default.allows(SourceOperation::Playback, SourceId::Flacora));
    }
}

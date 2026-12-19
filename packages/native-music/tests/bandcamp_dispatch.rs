use meowwave_native_music::{
    audio_provenance::{AudioOrigin, Method},
    provider_registry::{central::*, policy::DeviceSourcePolicies},
    source_resolution::{descriptor_provider, SearchPlan, SearchPolicy},
    MusicProvider, MusicSearchProvider,
};

#[test]
fn bandcamp_download_is_independent_and_revocable() {
    let registry = definitions();
    let rules = [SourceRule {
        source: SourceId::Bandcamp,
        operation: SourceOperation::Download,
        enabled: true,
        priority: 0,
    }];
    assert!(validate_rules(&rules, &registry).is_ok());
    let policy = |rules: &[SourceRule]| {
        DeviceSourcePolicies::default().intersect(&resolve(1, rules, &registry, |_, _| true))
    };
    let active = policy(&rules);
    let plan = SearchPlan::new(
        "C418",
        "stranger_think",
        247857,
        [],
        None,
        SearchPolicy::Download,
    );
    let mut tried = std::collections::HashSet::new();
    assert_eq!(
        plan.next_permitted_query(&active.download, &mut tried)
            .unwrap()
            .0,
        MusicSearchProvider::Bandcamp
    );
    assert!(!active.playback.enabled(MusicProvider::Bandcamp));
    assert!(!policy(&[]).download.enabled(MusicProvider::Bandcamp));
    assert_eq!(
        plan.next_permitted_query(&policy(&[]).download, &mut tried)
            .unwrap()
            .0,
        MusicSearchProvider::Soundcloud
    );
}

#[test]
fn stable_identity_survives_storage_without_credentials() {
    let key = "42:artist/song";
    assert_eq!(
        descriptor_provider("bandcamp", key),
        Some(MusicProvider::Bandcamp)
    );
    let origin =
        AudioOrigin::descriptor(MusicProvider::Bandcamp, key, Method::ProviderDownload, None)
            .unwrap();
    assert_eq!(
        AudioOrigin::from_header(&origin.header_value().unwrap()),
        Some(origin)
    );
    assert!(descriptor_provider("bandcamp", "42:artist/song?sig=x").is_none());
}

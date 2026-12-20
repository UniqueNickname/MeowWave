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
    let defaults = policy(&[]);
    assert!(defaults.playback.enabled(MusicProvider::Bandcamp));
    assert!(defaults.download.enabled(MusicProvider::Bandcamp));
    let revoked = policy(&[SourceRule {
        enabled: false,
        ..rules[0]
    }]);
    assert!(revoked.playback.enabled(MusicProvider::Bandcamp));
    assert!(!revoked.download.enabled(MusicProvider::Bandcamp));
    assert_eq!(
        plan.next_permitted_query(&revoked.download, &mut tried)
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

#[test]
fn only_bandcamp_locally_enabled_uses_server_defaults_for_sneaky_snitch() {
    let device: DeviceSourcePolicies = serde_json::from_str(
        r#"{"playback":{"youtube":{"enabled":false},"soundcloud":{"enabled":false},"hitmos_fm":{"enabled":false},"bandcamp":{"enabled":true},"netease":{"enabled":false},"khinsider":{"enabled":false}}}"#,
    ).unwrap();
    let effective = device.intersect(&resolve(1, &[], &definitions(), |_, _| true));
    let plan = SearchPlan::new(
        "Kevin MacLeod",
        "Sneaky Snitch",
        136000,
        [],
        None,
        SearchPolicy::Playback,
    )
    .with_provider_policy(&effective.playback);
    assert_eq!(
        plan.queries(),
        &[(
            MusicSearchProvider::Bandcamp,
            "Kevin MacLeod Sneaky Snitch".into()
        )]
    );
}

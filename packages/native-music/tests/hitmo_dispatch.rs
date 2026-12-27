use meowwave_native_music::{
    provider_registry::{
        central::{
            definitions, resolve, SourceId, SourceOperation, SourceRule, SourceSnapshot,
            SourceSurface,
        },
        policy::{DeviceSourcePolicies, ProviderPolicy, SkipReason},
    },
    source_resolution::{SearchPlan, SearchPolicy},
    MusicProvider, MusicSearchProvider,
};
use std::collections::{BTreeSet, HashSet};

fn plan(operation: SearchPolicy) -> SearchPlan {
    SearchPlan::new(
        "Kevin MacLeod",
        "Sneaky Snitch",
        136_000,
        [],
        None,
        operation,
    )
}

fn policy(rules: &[SourceRule]) -> SourceSnapshot {
    resolve(1, rules, &definitions(), |_, _| true)
}

#[test]
fn automatic_download_dispatches_hitmo_independently_of_youtube() {
    let hitmo = definitions()
        .into_iter()
        .find(|d| d.id == SourceId::HitmosFm)
        .unwrap();
    assert!(hitmo
        .admissions
        .iter()
        .any(|a| a.operation == SourceOperation::Download && a.surface == SourceSurface::Windows));
    let device: DeviceSourcePolicies = serde_json::from_str(r#"{"download":{"youtube":{"enabled":false},"soundcloud":{"priority":1},"hitmos_fm":{"priority":2}}}"#).unwrap();
    let defaults = device.intersect(&policy(&[]));
    let plan = plan(SearchPolicy::Download);
    let mut attempted = HashSet::new();
    let mut next = || plan.next_permitted_query(&defaults.download, &mut attempted);
    // The fresh server policy ranks Monochrome, Flacora, Bandcamp and NetEase
    // before Hitmo. The disabled YouTube provider still must not be dispatched.
    assert_eq!(next().unwrap().0, MusicSearchProvider::Monochrome);
    assert_eq!(next().unwrap().0, MusicSearchProvider::Flacora);
    assert_eq!(next().unwrap().0, MusicSearchProvider::Bandcamp);
    assert_eq!(next().unwrap().0, MusicSearchProvider::Netease);
    assert_eq!(
        next(),
        Some((
            MusicSearchProvider::HitmosFm,
            "Kevin MacLeod Sneaky Snitch".into()
        ))
    );
    assert_eq!(next().unwrap().0, MusicSearchProvider::Soundcloud);
    assert_eq!(next(), None);
    let preferred = device.intersect(&policy(&[SourceRule {
        operation: SourceOperation::Download,
        source: SourceId::HitmosFm,
        enabled: true,
        priority: 0,
    }]));
    assert_eq!(
        plan.next_permitted_query(&preferred.download, &mut HashSet::new())
            .unwrap()
            .0,
        MusicSearchProvider::HitmosFm
    );
}

#[test]
fn disabled_or_missing_download_rule_never_borrows_playback_permission() {
    let local: DeviceSourcePolicies =
        serde_json::from_str(r#"{"download":{"soundcloud":{"enabled":false}}}"#).unwrap();
    let rules = policy(&[SourceRule {
        operation: SourceOperation::Download,
        source: SourceId::HitmosFm,
        enabled: false,
        priority: 0,
    }]);
    let effective = local.intersect(&rules);
    let hitmo = MusicProvider::HitmosFm;
    assert_eq!(
        effective.download.disabled_reason(hitmo),
        Some(SkipReason::CentralDisabled)
    );
    assert_eq!(
        effective
            .download
            .disabled_reason(MusicProvider::Soundcloud),
        Some(SkipReason::LocalDisabled)
    );
    let allowed = plan(SearchPolicy::Download)
        .with_provider_policy(&effective.download)
        .queries()
        .iter()
        .map(|(p, _)| p.source())
        .collect::<BTreeSet<_>>();
    assert_eq!(
        allowed,
        BTreeSet::from([
            MusicProvider::Youtube,
            MusicProvider::Bandcamp,
            MusicProvider::Netease,
            MusicProvider::Flacora,
            MusicProvider::Monochrome,
        ])
    );
    for operation in [SearchPolicy::Playback, SearchPolicy::Prefetch] {
        assert!(plan(operation)
            .with_provider_policy(&effective.playback)
            .queries()
            .iter()
            .any(|(p, _)| p.source() == hitmo));
    }
    let missing = SourceSnapshot {
        hitmos_mirrors: None,
        version: 2,
        rules: vec![],
    };
    assert_eq!(
        local.intersect(&missing).download.disabled_reason(hitmo),
        Some(SkipReason::MissingRule)
    );
    assert_eq!(
        local
            .intersect(&SourceSnapshot::unavailable())
            .download
            .disabled_reason(hitmo),
        Some(SkipReason::CentralUnavailable)
    );
    assert_eq!(
        ProviderPolicy::unavailable().disabled_reason(hitmo),
        Some(SkipReason::LocalUnavailable)
    );
    assert_eq!(
        serde_json::to_value(&effective.download).unwrap()["hitmos_fm"],
        serde_json::json!({"enabled":false,"priority":null})
    );
}

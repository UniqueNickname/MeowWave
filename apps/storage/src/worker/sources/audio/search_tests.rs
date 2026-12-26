use super::*;

fn track(id: &str, title: &str) -> ExternalTrack {
    ExternalTrack {
        provider: MusicProvider::Soundcloud,
        external_id: id.into(),
        title: title.into(),
        channel: None,
        artists: vec!["Synthetic Artist".into()],
        duration_ms: Some(180_000),
    }
}

#[test]
fn search_admits_only_matched_new_descriptors_with_bounded_candidates() {
    let plan = storage_search_plan("Synthetic Artist", "Synthetic Song", 180_000, &[]).unwrap();
    let mut observed = ObservedCandidates::default();
    let mut seen = Seen::new();
    seen.insert(("soundcloud", "1".into()));
    let mut wrong_provider = track("44", "Synthetic Song");
    wrong_provider.provider = MusicProvider::Netease;
    let found = candidates(
        &plan,
        MusicProvider::Soundcloud,
        vec![
            track("1", "Synthetic Song"),
            track("2", "Synthetic Song (Remix)"),
            track("3", "Synthetic Song"),
            track("3", "Synthetic Song"),
            track("4", "Synthetic Song"),
            track("5", "Synthetic Song"),
            wrong_provider,
        ],
        &mut observed,
        &mut seen,
        &Trace::default(),
    );
    assert_eq!(found.len(), CANDIDATES_PER_QUERY);
    assert!(found
        .iter()
        .all(|track| ["3", "4", "5"].contains(&track.external_id.as_str())));
    assert!(found.iter().all(|track| plan.matches(track)));
}

#[test]
fn no_source_wait_requires_a_successful_empty_search_not_a_transient_failure() {
    let empty: Target = serde_json::from_value(json!({"kind":"resolve","sources":[]})).unwrap();
    assert!(exhausted_without_source(&empty, true, false, 0));
    assert!(!exhausted_without_source(&empty, false, false, 0));
    assert!(!exhausted_without_source(&empty, true, true, 0));
    assert!(!exhausted_without_source(&empty, true, false, 1));
    let registered: Target = serde_json::from_value(json!({
        "kind":"audio","sources":[{"id":"fixture","provider":"youtube","external_key":"syntheticxx"}]
    })).unwrap();
    assert!(!exhausted_without_source(&registered, true, false, 0));
    let manual: Target = serde_json::from_value(json!({
        "kind":"resolve","sources":[],"manual_youtube_id":"syntheticxx"
    }))
    .unwrap();
    assert!(!exhausted_without_source(&manual, true, false, 0));
}

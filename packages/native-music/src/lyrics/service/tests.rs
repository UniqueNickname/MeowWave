use super::*;

#[tokio::test]
async fn lrc_red_requires_a_current_enabled_rule_and_respects_priority() {
    use crate::provider_registry::central::SourceRule;
    let mut service = LyricsService::new().unwrap();
    service.lrc_red = LrcRedClient::from_contact("fixture@example.org");
    let query = LyricsQuery {
        title: "Fixture".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: Some(180_000),
        external_id: None,
        version_kind: None,
    };
    let mut snapshot = SourceSnapshot {
        version: 1,
        rules: vec![
            SourceRule {
                operation: SourceOperation::Lyrics,
                source: SourceId::Lrclib,
                enabled: true,
                priority: 1,
            },
            SourceRule {
                operation: SourceOperation::Lyrics,
                source: SourceId::LrcRed,
                enabled: false,
                priority: 2,
            },
        ],
    };
    assert_ne!(
        service
            .foreground_order(&snapshot, true)
            .first()
            .map(|(source, _)| *source),
        Some(SourceId::LrcRed)
    );
    assert_eq!(
        service
            .resolve_lrc_red(&query, &snapshot)
            .await
            .err()
            .unwrap()
            .error,
        LyricsError::LyricsProviderDisabled
    );
    snapshot.rules[1].enabled = true;
    assert_ne!(
        service
            .foreground_order(&snapshot, true)
            .first()
            .map(|(source, _)| *source),
        Some(SourceId::LrcRed)
    );
    snapshot.rules[1].priority = 0;
    assert_eq!(
        service
            .foreground_order(&snapshot, true)
            .first()
            .map(|(source, _)| *source),
        Some(SourceId::LrcRed)
    );
    assert_eq!(
        service.foreground_order(&snapshot, false),
        vec![(SourceId::LrcRed, 0)]
    );
    snapshot.version = 0;
    assert_ne!(
        service
            .foreground_order(&snapshot, true)
            .first()
            .map(|(source, _)| *source),
        Some(SourceId::LrcRed)
    );
}

#[tokio::test]
async fn denied_or_missing_policy_never_reserves_a_provider_request() {
    use crate::provider_registry::central::SourceRule;

    let mut service = LyricsService::new().unwrap();
    service.adapter = LrclibAdapter::new(true);
    let mut snapshot = SourceSnapshot {
        version: 1,
        rules: vec![SourceRule {
            enabled: false,
            operation: SourceOperation::Lyrics,
            source: SourceId::Lrclib,
            priority: 0,
        }],
    };
    let query = LyricsQuery {
        title: "Fixture".into(),
        artist: "Artist".into(),
        album: None,
        duration_ms: Some(180_000),
        external_id: None,
        version_kind: None,
    };
    assert_eq!(
        service.resolve(&query, None).await.err(),
        Some(LyricsError::LyricsUnavailable)
    );
    assert_eq!(
        service.resolve(&query, Some(&snapshot)).await.err(),
        Some(LyricsError::LyricsProviderDisabled)
    );
    snapshot.rules[0].enabled = true;
    assert!(service.network_check(Some(&snapshot)).is_ok());
    service.adapter = LrclibAdapter::new(false);
    assert_eq!(
        service.resolve(&query, Some(&snapshot)).await.err(),
        Some(LyricsError::LyricsProviderDisabled)
    );
    assert!(service.budget.lock().await.requests.is_empty());
}

#[test]
fn fallback_slots_are_bounded_by_configured_budget() {
    let mut query = LyricsQuery {
        title: "Song".into(),
        artist: "Artist".into(),
        album: Some("Album".into()),
        duration_ms: Some(180_000),
        external_id: None,
        version_kind: None,
    };
    assert_eq!(lookup_slots(&query, 30), 3);
    assert_eq!(lookup_slots(&query, 2), 2);
    assert_eq!(lookup_slots(&query, 1), 1);
    query.album = None;
    assert_eq!(lookup_slots(&query, 30), 2);
    query.external_id = Some("1".into());
    assert_eq!(lookup_slots(&query, 30), 1);
}

#[test]
fn background_delay_tracks_window_and_retry_after() {
    let start = Instant::now();
    let mut budget = Budget {
        requests: VecDeque::new(),
        retry_until: None,
        limit: 2,
    };
    assert_eq!(budget.delay(start, 1), Duration::ZERO);
    assert!(budget.reserve(start));
    assert_eq!(budget.delay(start, 1), INTERVAL);
    // A two-request search must not start with only one slot left.
    assert_eq!(budget.delay(start + INTERVAL, 2), WINDOW - INTERVAL);
    assert!(budget.reserve(start + INTERVAL));
    assert_eq!(budget.delay(start + INTERVAL, 1), WINDOW - INTERVAL);
    assert_eq!(budget.delay(start + WINDOW, 1), Duration::ZERO);
    budget.retry_until = Some(start + Duration::from_secs(120));
    assert_eq!(budget.delay(start + WINDOW, 1), WINDOW);
}

#[test]
fn interval_window_and_retry_after_are_enforced() {
    let start = Instant::now();
    let mut budget = Budget {
        requests: VecDeque::new(),
        retry_until: None,
        limit: 2,
    };
    assert!(budget.reserve(start));
    assert!(!budget.reserve(start + Duration::from_millis(499)));
    assert!(budget.reserve(start + INTERVAL));
    assert!(!budget.reserve(start + Duration::from_secs(1)));
    assert!(budget.reserve(start + WINDOW));
    budget.retry_until = Some(start + Duration::from_secs(120));
    assert!(!budget.reserve(start + Duration::from_secs(90)));
    assert!(budget.reserve(start + Duration::from_secs(120)));
}

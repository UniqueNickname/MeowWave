use super::*;

#[test]
fn fixed_radio_cache_uses_seed_identity_not_stream_or_retry_id() {
    let origin = Url::parse("https://server.example/").unwrap();
    let seed = Uuid::new_v4();
    let make = |seed_id, refresh_radio| {
        Request::new(
            &origin,
            Action::Start {
                seed_kind: SeedKind::Artist,
                seed_id,
                operation_id: Uuid::new_v4(),
                refresh_radio,
            },
        )
        .unwrap()
    };
    let first = make(seed, None);
    let refresh = make(seed, Some(true));
    assert_ne!(first.operation_id, refresh.operation_id);
    assert_eq!(
        first.fixed_radio_cache_key(),
        refresh.fixed_radio_cache_key()
    );
    assert_ne!(
        first.fixed_radio_cache_key(),
        make(Uuid::new_v4(), None).fixed_radio_cache_key()
    );
    assert_eq!(refresh.body.unwrap()["refresh_radio"], true);
}

#[test]
fn radio_refill_carries_stream_revision_and_retry_identity() {
    let origin = Url::parse("https://server.example/").unwrap();
    let stream_id = Uuid::new_v4();
    let operation_id = Uuid::new_v4();
    let request = Request::new(
        &origin,
        Action::Next {
            stream_id,
            revision: 3,
            operation_id,
        },
    )
    .unwrap();
    assert_eq!(request.method, Method::POST);
    assert_eq!(
        request.url.path(),
        format!("/v1/me/recommendations/streams/{stream_id}/next")
    );
    assert_eq!(
        request.body,
        Some(json!({"expected_revision": 3, "count": 5}))
    );
    assert_eq!(request.operation_id, Some(operation_id));
    assert!(matches!(
        Request::new(
            &origin,
            Action::Next {
                stream_id,
                revision: 0,
                operation_id
            }
        ),
        Err(AuthError::ValidationFailed)
    ));
}

#[test]
fn thematic_requests_up_to_six_collections() {
    let origin = Url::parse("https://server.example/").unwrap();
    let request = Request::new(
        &origin,
        Action::Collections {
            kind: CollectionKind::Thematic,
        },
    )
    .unwrap();
    let query = request.url.query().unwrap();
    assert_eq!(query, "kind=thematic&limit=6");
}

#[test]
fn collection_cursor_is_opaque_and_scoped_to_the_requested_view() {
    let origin = Url::parse("https://server.example/").unwrap();
    let collection_id = Uuid::new_v4();
    let cursor = "sealed&view=other";
    let request = Request::new(
        &origin,
        Action::Items {
            collection_id,
            home: true,
            cursor: Some(cursor.into()),
        },
    )
    .unwrap();
    assert_eq!(request.method, Method::GET);
    assert_eq!(
        request.url.path(),
        format!("/v1/me/recommendations/collections/{collection_id}/items")
    );
    let parameters: Vec<_> = request.url.query_pairs().collect();
    assert_eq!(parameters.len(), 2);
    assert_eq!((&*parameters[0].0, &*parameters[0].1), ("view", "home"));
    assert_eq!((&*parameters[1].0, &*parameters[1].1), ("cursor", cursor));
}

#[test]
fn wave_start_has_no_radio_seed_or_snapshot_cache_key() {
    let origin = Url::parse("https://server.example/").unwrap();
    let operation_id = Uuid::new_v4();
    let request = Request::new(&origin, Action::StartWave { operation_id }).unwrap();
    assert_eq!(request.method, Method::POST);
    assert_eq!(request.url.path(), "/v1/me/recommendations/streams");
    assert_eq!(request.body, Some(json!({"kind":"wave"})));
    assert_eq!(request.operation_id, Some(operation_id));
    assert!(request.fixed_radio_cache_key().is_none());
}

use super::*;

async fn read_page(
    state: &AuthClient,
    view: CatalogView,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let ticket = state.collection_reads.start(None)?;
    read_page_cancellable(state, view, cursor, &ticket).await
}

#[test]
fn recent_and_liked_recordings_use_the_verified_local_snapshot() {
    use crate::{
        auth::{offline::tests::signed_grant, OfflineAccess, Role, Session, Status, User},
        library::profile_db::{open_database, profile_path},
    };
    use std::{net::TcpListener, time::SystemTime};
    use zeroize::Zeroizing;

    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        drop(listener);
        let mut session = Session::fixture(
            origin.clone(),
            Uuid::new_v4(),
            Zeroizing::new(String::new()),
            Zeroizing::new(String::new()),
            User {
                id: Uuid::new_v4(),
                username: "test".into(),
                role: Role::User,
                status: Status::Active,
                version: 1,
            },
            None,
        );
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
        let grant = signed_grant(session.user.id, session.device, now, now + 60, 1);
        session.replace_test_offline(OfflineAccess::from_reply(
            None,
            Some(grant),
            session.user.id,
            session.device,
        ));
        let mut database = open_database(&profile_path(directory.path(), &origin, session.user.id))
            .await
            .unwrap();
        sqlx::query("WITH RECURSIVE n(i) AS (SELECT 0 UNION ALL SELECT i+1 FROM n WHERE i < 10)
                     INSERT INTO cached_entities
                     SELECT 'recording', id, 1, json_object('id', id, 'title', 'Track ' || i,
                         'artists', json_array(), 'version_kind', 'original', 'added_at',
                         CASE WHEN i = 0 THEN '2026-01-01T00:00:00.001Z' ELSE '2026-01-01T00:00:00Z' END)
                     FROM (SELECT i, printf('00000000-0000-4000-8000-%012x', i) AS id FROM n)")
            .execute(&mut database).await.unwrap();
        sqlx::query(
            "INSERT INTO sync_state (scope, cursor, written_at) VALUES ('library', 'first', 0)",
        )
        .execute(&mut database)
        .await
        .unwrap();
        let [remote, another] = [Uuid::new_v4(), Uuid::new_v4()];
        let first_id = "00000000-0000-4000-8000-000000000000";
        for (device, recording, status, date) in [
            (
                session.device,
                first_id,
                "available",
                "2026-01-03T00:00:00Z",
            ),
            (remote, first_id, "missing", "2026-01-02T00:00:00Z"),
            (another, first_id, "available", "2026-01-01T00:00:00Z"),
            (
                remote,
                "00000000-0000-4000-8000-000000000001",
                "removed",
                "2026-01-03T00:00:00Z",
            ),
        ] {
            sqlx::query("INSERT INTO cached_entities VALUES ('availability', ?, 1, ?)")
                .bind(format!("{device}/{recording}"))
                .bind(
                    serde_json::json!({"device_id":device,"recording_id":recording,
                    "state":status,"updated_at":date})
                    .to_string(),
                )
                .execute(&mut database)
                .await
                .unwrap();
        }
        *state.lock_session().await = Some(session);

        let first = read_page(&state, CatalogView::Recent, None).await.unwrap();
        assert!(first.cached);
        assert!(
            matches!(&first.items[0], CatalogEntry::Recording { device_reports, .. } if device_reports.is_empty())
        );
        sqlx::query("UPDATE sync_state SET include_availability = 1")
            .execute(&mut database)
            .await
            .unwrap();
        let first = read_page(&state, CatalogView::Recent, None).await.unwrap();
        let projection = serde_json::to_value(&first.items).unwrap();
        assert_eq!(
            projection[0]["device_reports"],
            serde_json::json!([
                {"device_id":remote,"state":"missing","updated_at":"2026-01-02T00:00:00Z"},
                {"device_id":another,"state":"available","updated_at":"2026-01-01T00:00:00Z"}
            ])
        );
        assert!(projection[1].get("device_reports").is_none());
        let mut repeated: Vec<CatalogEntry> = serde_json::from_value(serde_json::json!([
            projection[0].clone(),
            projection[0].clone()
        ]))
        .unwrap();
        let device = state.lock_session().await.as_ref().unwrap().device;
        attach_local_info(&mut database, device, &mut repeated)
            .await
            .unwrap();
        let repeated = serde_json::to_value(repeated).unwrap();
        assert_eq!(repeated[0]["device_reports"], repeated[1]["device_reports"]);
        let titles = |page: CatalogPage<CatalogEntry>| {
            page.items
                .into_iter()
                .map(|entry| match entry {
                    CatalogEntry::Recording { recording, .. } => recording.title,
                    CatalogEntry::Artist { .. }
                    | CatalogEntry::Release { .. }
                    | CatalogEntry::CatalogOnly { .. } => {
                        panic!("expected recording")
                    }
                })
                .collect::<Vec<_>>()
        };
        let search = || CatalogView::Search {
            query: "track".into(),
            filter: Some(CatalogFilter::Recording),
            seed: Some(true),
        };
        let cached_search = read_page(&state, search(), None).await.unwrap();
        assert!(cached_search.cached);
        assert_eq!(cached_search.items.len(), 10);
        let next = cached_search.next_cursor.unwrap();
        assert!(next.starts_with("local-search:"));
        let rest = read_page(&state, search(), Some(&next)).await.unwrap();
        assert_eq!(titles(rest), ["Track 10"]);
        let cursor = first.next_cursor.clone().unwrap();
        assert_eq!(
            titles(first),
            [0, 10, 9, 8, 7, 6, 5, 4, 3, 2].map(|i| format!("Track {i}"))
        );
        let last = read_page(&state, CatalogView::Recent, Some(&cursor))
            .await
            .unwrap();
        assert!(last.next_cursor.is_none());
        assert_eq!(titles(last), ["Track 1"]);
        assert_eq!(
            read_page(&state, CatalogView::Liked, None).await.err(),
            Some(AuthError::ServerUnreachable)
        );
        sqlx::raw_sql(
            "UPDATE sync_state SET include_likes = 1;
             INSERT INTO cached_entities VALUES
                 ('recording', '00000000-0000-4000-8000-00000000000b', 1,
                  '{\"id\":\"00000000-0000-4000-8000-00000000000b\",\"title\":\"Track 11\",\"artists\":[],\"version_kind\":\"original\"}'),
                 ('recording_redirect', '00000000-0000-4000-8000-00000000000c', 1,
                  '{\"recording_id\":\"00000000-0000-4000-8000-000000000001\"}');
             INSERT INTO cached_entities
             SELECT 'like', entity_id, 1, json_object('active',
                    entity_id != '00000000-0000-4000-8000-000000000000',
                    'changed_at', '2026-01-01T00:00:00Z')
             FROM cached_entities WHERE kind = 'recording';
             INSERT INTO cached_entities VALUES ('like', '00000000-0000-4000-8000-00000000000c', 1,
                 '{\"active\":true,\"changed_at\":\"2026-01-01T00:00:00.001Z\"}');",
        ).execute(&mut database).await.unwrap();
        let liked = read_page(&state, CatalogView::Liked, None).await.unwrap();
        assert!(liked.cached);
        assert!(
            matches!(&liked.items[0], CatalogEntry::Recording { recording, .. }
            if matches!(&recording.like, Some(status) if status.active && !status.pending && !status.conflict))
        );
        {
            let current = state.lock_session().await;
            let session = current.as_ref().unwrap();
            let complete = cached_recordings(&state, session, None, true, true)
                .await
                .unwrap();
            assert!(complete.items.len() > PAGE_SIZE as usize);
            assert!(complete.next_cursor.is_none());
        }
        let liked_cursor = liked.next_cursor.clone().unwrap();
        assert_eq!(
            titles(liked),
            [1, 11, 10, 9, 8, 7, 6, 5, 4, 3].map(|i| format!("Track {i}"))
        );
        let page = read_page(&state, CatalogView::Liked, Some(&liked_cursor))
            .await
            .unwrap();
        assert!(page.next_cursor.is_none());
        assert_eq!(titles(page), ["Track 2"]);
        let recording = Uuid::parse_str("00000000-0000-4000-8000-000000000001").unwrap();
        let operation = Uuid::new_v4();
        for _ in 0..2 {
            crate::library::likes::enqueue(&mut database, recording, operation, false)
                .await
                .unwrap();
        }
        let edits: i64 = sqlx::query_scalar("SELECT count(*) FROM outbox WHERE kind = 'like'")
            .fetch_one(&mut database)
            .await
            .unwrap();
        assert_eq!(edits, 1);
        let pending = read_page(&state, CatalogView::Liked, None).await.unwrap();
        assert!(pending.likes_pending);
        assert!(pending.next_cursor.is_none());
        assert_eq!(
            titles(pending),
            (2..=11)
                .rev()
                .map(|i| format!("Track {i}"))
                .collect::<Vec<_>>()
        );
        assert_eq!(
            read_page(&state, CatalogView::Liked, Some(&liked_cursor))
                .await
                .err(),
            Some(AuthError::SyncConflict)
        );
        sqlx::query("DELETE FROM outbox WHERE op_id = ?")
            .bind(operation.to_string())
            .execute(&mut database)
            .await
            .unwrap();
        assert_eq!(
            read_page(&state, CatalogView::Liked, Some(&cursor))
                .await
                .err(),
            Some(AuthError::SyncConflict)
        );
        let search = CatalogView::Search {
            query: "Track".into(),
            seed: None,
            filter: None,
        };
        assert_eq!(
            read_page(&state, search, Some(&cursor)).await.err(),
            Some(AuthError::ValidationFailed)
        );
        sqlx::raw_sql(
            "UPDATE sync_state SET cursor = 'second';
             UPDATE cached_entities SET payload = '{\"active\":false,\"changed_at\":\"2026-01-02T00:00:00Z\"}'
                 WHERE kind = 'like' AND entity_id = '00000000-0000-4000-8000-000000000001';",
        )
            .execute(&mut database)
            .await
            .unwrap();
        assert_eq!(
            read_page(&state, CatalogView::Recent, Some(&cursor))
                .await
                .err(),
            Some(AuthError::SyncConflict)
        );
        assert_eq!(
            read_page(&state, CatalogView::Liked, Some(&liked_cursor))
                .await
                .err(),
            Some(AuthError::SyncConflict)
        );
        let updated = read_page(&state, CatalogView::Liked, None).await.unwrap();
        assert!(updated.next_cursor.is_none());
        assert_eq!(
            titles(updated),
            (2..=11)
                .rev()
                .map(|i| format!("Track {i}"))
                .collect::<Vec<_>>()
        );
        // ADR-16: an expired grant does not end the local session.
        // The grant remains valid regardless of `exp` elapsed time.
        {
            let mut current = state.lock_session().await;
            let session = current.as_mut().unwrap();
            let expired = signed_grant(session.user.id, session.device, now - 60, now - 1, 1);
            session.replace_test_offline(OfflineAccess::from_reply(
                None,
                Some(expired),
                session.user.id,
                session.device,
            ));
        }
        // The expired grant still allows access; the access token is empty
        // so fetch_page fails, but cached_recordings is returned (the
        // local snapshot remains available).
        assert!(read_page(&state, CatalogView::Recent, None).await.is_ok());
        assert!(read_page(&state, CatalogView::Liked, None).await.is_ok());
    });
}

#[test]
fn keeps_search_terms_and_cursors_inside_their_query_parameters() {
    let base = Url::parse("https://server.example.test/library/").unwrap();
    let view = CatalogView::Search {
        query: "Луна & kind=recording#".to_owned(),
        seed: None,
        filter: Some(CatalogFilter::Artist),
    };
    let url = page_url(&base, &view, Some("cursor&limit=250")).unwrap();
    assert_eq!(url.path(), "/library/v1/catalog/search");
    assert_eq!(
        url.query_pairs().collect::<Vec<_>>(),
        [
            ("q".into(), "Луна & kind=recording#".into()),
            ("kind".into(), "artist".into()),
            ("limit".into(), "10".into()),
            ("cursor".into(), "cursor&limit=250".into())
        ]
    );
}

#[test]
fn accepts_mixed_search_results_with_releases() {
    let id = Uuid::new_v4();
    let page: CatalogPage<CatalogEntry> = serde_json::from_value(serde_json::json!({
        "items": [
            {"kind": "artist", "artist": {"id": id, "name": "Artist"}},
            {"kind": "recording", "recording": {"id": id, "title": "Track", "artists": [], "version_kind": "original"}},
            {"kind": "release", "release": {"id": id, "title": "Album", "artists": [], "type": "album"}}
        ],
        "has_more": false
    }))
    .unwrap();
    assert_eq!(page.items.len(), 3);
    assert!(
        matches!(&page.items[2], CatalogEntry::Release { release } if release.title == "Album")
    );
    let view = CatalogView::Search {
        query: "Album".into(),
        seed: None,
        filter: Some(CatalogFilter::Release),
    };
    let base = Url::parse("https://server.example.test/").unwrap();
    assert!(page_url(&base, &view, None)
        .unwrap()
        .query_pairs()
        .any(|(key, value)| key == "kind" && value == "release"));
}

#[test]
fn opens_release_and_artist_pages_with_scoped_pagination() {
    let base = Url::parse("https://server.example.test/library/").unwrap();
    let id = Uuid::new_v4();
    let artist = page_url(&base, &CatalogView::Artist { id }, Some("next&limit=250")).unwrap();
    assert_eq!(
        artist.path(),
        format!("/library/v1/catalog/artists/{id}/releases")
    );
    assert_eq!(
        artist.query_pairs().collect::<Vec<_>>(),
        [
            ("limit".into(), "10".into()),
            ("cursor".into(), "next&limit=250".into())
        ]
    );
    let release = page_url(&base, &CatalogView::Release { id }, None).unwrap();
    assert_eq!(
        release.path(),
        format!("/library/v1/catalog/releases/{id}/recordings")
    );
}

#[test]
fn local_catalog_entity_url_preserves_type_and_bounded_cursor() {
    let base = Url::parse("http://localhost:8787/library/").unwrap();
    let view = CatalogView::LocalEntity {
        scope: CatalogFilter::Release,
        id: "BBBBBBBBBBBBBBBBBBBBB1".into(),
    };
    let url = page_url(&base, &view, Some("opaque")).unwrap();
    assert_eq!(
        url.path(),
        "/library/v1/catalog/local/release/BBBBBBBBBBBBBBBBBBBBB1"
    );
    assert_eq!(
        url.query_pairs().collect::<Vec<_>>(),
        [
            ("limit".into(), "10".into()),
            ("cursor".into(), "opaque".into())
        ]
    );
    let malformed = CatalogView::LocalEntity {
        scope: CatalogFilter::Release,
        id: "../recordings".into(),
    };
    assert!(matches!(
        page_url(&base, &malformed, None),
        Err(AuthError::ValidationFailed)
    ));
}

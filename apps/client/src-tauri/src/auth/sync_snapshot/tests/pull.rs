use super::*;

#[test]
fn update_pulls_playlist_positions_and_recovers_an_expired_cursor() {
    use crate::auth::{Role, User};
    use std::{
        io::{BufRead, BufReader, Write},
        net::TcpListener,
    };
    use zeroize::Zeroizing;

    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin =
            api::server_url(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let (account, playlist, item, recording, snapshot) = (
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
            Uuid::new_v4(),
        );
        *state.session.lock().await = Some(Session {
            origin: origin.clone(),
            device: Uuid::new_v4(),
            access: Zeroizing::new("x".repeat(43)),
            refresh: Zeroizing::new("y".repeat(43)),
            pending_refresh: None,
            offline: None,
            user: User {
                id: account,
                username: "test".into(),
                role: Role::User,
                status: Status::Active,
                version: 1,
            },
        });
        let path = profile_path(&state.data_root, &origin, account);
        let mut cache = Cache::open(&path).await.unwrap();
        let mut old_recording = row(1, "Removed");
        old_recording.entity_id = recording;
        cache.stage(vec![old_recording]).await.unwrap();
        cache.publish("old-cursor").await.unwrap();
        let [first_device, second_device] = [Uuid::from_u128(1), Uuid::from_u128(2)];
        let snapshot_request =
            "POST /v1/sync/snapshots?include_likes=true&include_availability=true&include_releases=true";
        let report = |seq, device, version, status| {
            json!({
                "seq":seq,"scope":"personal","kind":"availability","entity_id":recording,
                "version":version,"action":"upsert","payload":{"recording_id":recording,
                "device_id":device,"state":status,"updated_at":"2026-01-01T00:00:00Z"}
            })
        };
        let mut replies = vec![
            (
                "GET /v1/sync/pull?cursor=old-cursor".to_owned(),
                "200 OK",
                json!({
                    "items":[{"seq":5,"scope":"personal","kind":"playlist","entity_id":playlist,"version":2,
                    "action":"upsert","payload":{"id":playlist,"title":"Updated","item_count":1,"revision":2}}],
                    "has_more":true,"next_cursor":"page-two"
                }),
            ),
            (
                format!("GET /v1/me/playlists/{playlist}/items?version=2"),
                "200 OK",
                json!({
                    "items":[{"id":item,"recording_id":recording,"position":0}]
                }),
            ),
            (
                "GET /v1/sync/pull?cursor=page-two".to_owned(),
                "200 OK",
                json!({
                    "items":[{"seq":6,"scope":"catalog","kind":"recording","entity_id":recording,"version":2,"action":"delete"}],
                    "has_more":false,"next_cursor":"committed"
                }),
            ),
            (
                "GET /v1/sync/pull?cursor=committed".to_owned(),
                "410 Gone",
                json!({"code":"CURSOR_EXPIRED"}),
            ),
            (
                snapshot_request.to_owned(),
                "201 Created",
                json!({"id":snapshot,"snapshot_cursor":"restored"}),
            ),
            (
                format!("GET /v1/sync/snapshots/{snapshot}"),
                "200 OK",
                json!({"items":[{"seq":1,"scope":"personal","kind":"like","entity_id":recording,"version":1,
                    "action":"upsert","payload":{"entity_id":recording,"active":true,"version":1,
                    "changed_at":"2026-01-01T00:00:00Z"}},
                    report(2, first_device, 2, "available"), report(3, second_device, 1, "removed")],
                    "has_more":false}),
            ),
            (
                "GET /v1/sync/pull?cursor=restored".to_owned(),
                "200 OK",
                json!({"items":[{"seq":7,"scope":"personal","kind":"like","entity_id":recording,"version":2,
                    "action":"upsert","payload":{"entity_id":recording,"active":false,"version":2,
                    "changed_at":"2026-01-02T00:00:00Z"}},
                    report(8, first_device, 3, "missing")],"has_more":false,"next_cursor":"likes-updated"}),
            ),
            (
                snapshot_request.to_owned(),
                "503 Service Unavailable",
                json!({"code":"SERVICE_UNAVAILABLE"}),
            ),
            (
                snapshot_request.to_owned(),
                "201 Created",
                json!({"id":snapshot,"snapshot_cursor":"upgraded"}),
            ),
        ];
        const POSITIONS: usize = 10_000;
        const ITEMS_PAGE_SIZE: usize = 25;
        let large_playlist = Uuid::new_v4();
        let item_id = |index: usize| Uuid::from_u128(index as u128 + 1);
        let card = |revision| json!({"id":large_playlist,"title":"Large mix","revision":revision,"item_count":POSITIONS});
        let snapshot_rows: Vec<_> = [
            json!({"seq":1,"scope":"catalog","kind":"recording","entity_id":recording,
                "version":1,"action":"upsert","payload":{"id":recording,"title":"Track"}}),
            json!({"seq":2,"scope":"personal","kind":"playlist","entity_id":large_playlist,
                "version":1,"action":"upsert","payload":card(1)}),
        ]
        .into_iter()
        .chain((0..POSITIONS).map(|position| {
            let id = item_id(position);
            json!({"seq":position + 3,"scope":"personal","kind":"playlist_item","entity_id":id,
                "version":1,"action":"upsert","payload":{
                    "id":id,"recording_id":recording,"playlist_id":large_playlist,"position":position}})
        }))
        .collect();
        for (page, items) in snapshot_rows.chunks(PAGE_SIZE).enumerate() {
            let path = format!("GET /v1/sync/snapshots/{snapshot}?limit={PAGE_SIZE}");
            let path = if page == 0 {
                path
            } else {
                format!("{path}&cursor=snapshot-{page}")
            };
            let has_more = (page + 1) * PAGE_SIZE < snapshot_rows.len();
            let next_cursor = has_more.then(|| format!("snapshot-{}", page + 1));
            replies.push((
                format!("{path} "),
                "200 OK",
                json!({"items":items,"has_more":has_more,"next_page_cursor":next_cursor}),
            ));
        }
        let pull_large_playlist = (
            "GET /v1/sync/pull?cursor=upgraded&".to_owned(),
            "200 OK",
            json!({"items":[{"seq":9,"scope":"personal","kind":"playlist","entity_id":large_playlist,
                "version":2,"action":"upsert","payload":card(2)}],
                "has_more":false,"next_cursor":"resumed"}),
        );
        let positions_path = format!(
            "GET /v1/me/playlists/{large_playlist}/items?version=2&limit={ITEMS_PAGE_SIZE}"
        );
        let positions_page = |start: usize| {
            let end = (start + ITEMS_PAGE_SIZE).min(POSITIONS);
            let next_cursor = (end < POSITIONS).then(|| format!("positions-{end}"));
            let items: Vec<_> = (start..end)
                .map(|position| {
                    let id = item_id((position + POSITIONS - 1) % POSITIONS);
                    json!({"id":id,"recording_id":recording,"position":position})
                })
                .collect();
            json!({"items":items,"has_more":next_cursor.is_some(),"next_cursor":next_cursor})
        };
        replies.extend([
            pull_large_playlist.clone(),
            (format!("{positions_path} "), "200 OK", positions_page(0)),
            (
                format!("{positions_path}&cursor=positions-{ITEMS_PAGE_SIZE} "),
                "503 Service Unavailable",
                json!({"code":"SERVICE_UNAVAILABLE"}),
            ),
            pull_large_playlist,
            (format!("{positions_path} "), "200 OK", positions_page(0)),
        ]);
        for start in (ITEMS_PAGE_SIZE..POSITIONS).step_by(ITEMS_PAGE_SIZE) {
            replies.push((
                format!("{positions_path}&cursor=positions-{start} "),
                "200 OK",
                positions_page(start),
            ));
        }
        let server = std::thread::spawn(move || {
            for (path, status, body) in replies {
                let (mut stream, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(&stream).lines();
                let request = lines.next().unwrap().unwrap();
                assert!(request.starts_with(&path), "{request}");
                if path.starts_with("GET /v1/sync/pull") {
                    assert!(request.contains("include_likes=true"), "{request}");
                    assert!(request.contains("include_availability=true"), "{request}");
                    assert!(request.contains("include_releases=true"), "{request}");
                }
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let body = body.to_string();
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
        });
        update(&state, Uuid::new_v4()).await.unwrap();
        let projected: (String, String, String) = sqlx::query_as(
            "SELECT entity_id, json_extract(payload, '$.playlist_id'), cursor
             FROM cached_entities CROSS JOIN sync_state WHERE kind = 'playlist_item'",
        )
        .fetch_one(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(
            projected,
            (item.to_string(), playlist.to_string(), "committed".into())
        );
        let recordings: i64 =
            sqlx::query_scalar("SELECT count(*) FROM cached_entities WHERE kind = 'recording'")
                .fetch_one(&mut cache.database)
                .await
                .unwrap();
        assert_eq!(recordings, 0);

        update(&state, Uuid::new_v4()).await.unwrap();
        let cached_like =
            |cursor: &str, version: i64, active: bool| (version, active, cursor.to_owned());
        let read = "SELECT version, json_extract(payload, '$.active'), cursor
                    FROM cached_entities CROSS JOIN sync_state WHERE kind = 'like'";
        let availability = "SELECT version, json_extract(payload, '$.state'), cursor
                            FROM cached_entities CROSS JOIN sync_state WHERE kind = 'availability'
                            ORDER BY json_extract(payload, '$.device_id')";
        let updated: (i64, bool, String) = sqlx::query_as(read)
            .fetch_one(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(updated, cached_like("likes-updated", 2, false));

        let reports: Vec<(i64, String, String)> = sqlx::query_as(availability)
            .fetch_all(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(
            reports,
            [
                (3, "missing".into(), "likes-updated".into()),
                (1, "removed".into(), "likes-updated".into())
            ]
        );
        sqlx::query("UPDATE sync_state SET include_availability = 0")
            .execute(&mut cache.database)
            .await
            .unwrap();
        let operation = Uuid::new_v4();
        assert_eq!(
            update(&state, operation).await,
            Err(AuthError::ServiceUnavailable)
        );
        let unchanged: (i64, bool, String) = sqlx::query_as(read)
            .fetch_one(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(unchanged, updated);
        assert_eq!(
            sqlx::query_as::<_, (i64, String, String)>(availability)
                .fetch_all(&mut cache.database)
                .await
                .unwrap(),
            reports
        );
        assert_eq!(
            update(&state, operation).await,
            Err(AuthError::ServiceUnavailable)
        );
        let upgraded: (String, bool, bool, i64) = sqlx::query_as(
            "SELECT cursor, include_likes, include_availability,
                    (SELECT count(*) FROM cached_entities WHERE kind IN ('like', 'availability')) FROM sync_state",
        ).fetch_one(&mut cache.database).await.unwrap();
        assert_eq!(upgraded, ("upgraded".into(), true, true, 0));
        let ordered_positions = "SELECT version, entity_id, json_extract(payload, '$.position')
            FROM cached_entities WHERE kind = 'playlist_item' ORDER BY 3";
        let positions: Vec<(i64, String, i64)> = sqlx::query_as(ordered_positions)
            .fetch_all(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(positions.len(), POSITIONS);
        for (index, position) in positions.into_iter().enumerate() {
            assert_eq!(position, (1, item_id(index).to_string(), index as i64));
        }

        update(&state, operation).await.unwrap();
        let positions: Vec<(i64, String, i64)> = sqlx::query_as(ordered_positions)
            .fetch_all(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(positions.len(), POSITIONS);
        for (index, position) in positions.into_iter().enumerate() {
            let id = item_id((index + POSITIONS - 1) % POSITIONS);
            assert_eq!(position, (2, id.to_string(), index as i64));
        }
        let cursor: String = sqlx::query_scalar("SELECT cursor FROM sync_state")
            .fetch_one(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(cursor, "resumed");
        server.join().unwrap();
    });
}

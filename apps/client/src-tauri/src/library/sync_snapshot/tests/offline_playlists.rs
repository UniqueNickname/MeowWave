use super::*;

#[test]
fn offline_deletion_hides_playlist_until_pull_applies_tombstone() {
    use crate::{
        auth::{offline::tests::signed_grant, Role, SessionReply, User},
        library::playlists,
    };
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin =
            api::server_url(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let [account, device, playlist, item, rename, operation] =
            std::array::from_fn(|_| Uuid::new_v4());
        let now = UNIX_EPOCH.elapsed().unwrap().as_secs();
        let session = || {
            SessionReply {
                device_id: None,
                desktop_authorized: None,
                user: User {
                    id: account,
                    username: "test".into(),
                    role: Role::User,
                    status: Status::Active,
                    version: 1,
                },
                access_token: "x".repeat(43),
                refresh_token: "y".repeat(43),
                offline_grant: Some(signed_grant(account, device, now, now + 60, 1)),
            }
            .into_session(origin.clone(), device, None)
            .unwrap()
        };
        let path = profile_path(directory.path(), &origin, account).unwrap();
        let mut cache = Cache::open(&path).await.unwrap();
        let card = json!({"id":playlist,"title":"Mix","revision":2,"item_count":1});
        sqlx::query("INSERT INTO cached_entities VALUES ('playlist', ?, 2, ?)")
            .bind(playlist.to_string())
            .bind(card.to_string())
            .execute(&mut cache.database)
            .await
            .unwrap();
        sqlx::query("INSERT INTO cached_entities VALUES ('playlist_item', ?, 2, ?)")
            .bind(item.to_string())
            .bind(json!({"id":item,"playlist_id":playlist,"position":0,"recording_id":Uuid::new_v4()}).to_string())
            .execute(&mut cache.database)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO sync_state (scope,cursor,written_at,include_likes,include_availability,include_releases)
                     VALUES ('library','before',0,1,1,1)",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        let current = session();
        playlists::outbox::edit_metadata(
            &state,
            &current,
            playlist,
            rename,
            2,
            playlists::outbox::MetadataPatch {
                title: Some("New mix".into()),
                description: None,
                cover: None,
            },
        )
        .await
        .unwrap();
        assert_eq!(
            playlists::outbox::delete(&state, &current, playlist, operation, 1).await,
            Err(AuthError::SyncConflict)
        );
        for _ in 0..2 {
            playlists::outbox::delete(&state, &current, playlist, operation, 2)
                .await
                .unwrap();
        }
        drop(state);
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        *state.lock_session().await = Some(session());
        let listing = || playlists::read_playlist_page(&state, None);
        let page = serde_json::to_value(listing().await.unwrap()).unwrap();
        assert_eq!(page["items"], json!([]));
        let expected_rename = json!({"operations":[{"op_id":rename,"local_seq":1,"kind":"playlist_edit",
            "entity_id":playlist,"base_version":2,"payload":{"title":"New mix"}}]});
        let expected_delete = json!({"operations":[{"op_id":operation,"local_seq":2,"kind":"playlist_delete",
            "entity_id":playlist,"base_version":3,"payload":{}}]});
        let worker = std::thread::spawn(move || {
            for (method, request, reply) in [
                (
                    "POST /v1/sync/push",
                    Some(&expected_rename),
                    Some(json!({"receipts":[{
                    "op_id":rename,"status":"applied","version":3,
                    "current":{"id":playlist,"title":"New mix","revision":3,"item_count":1}}]})),
                ),
                ("POST /v1/sync/push", Some(&expected_delete), None),
                (
                    "POST /v1/sync/push",
                    Some(&expected_delete),
                    Some(
                        json!({"receipts":[{"op_id":operation,"status":"duplicate","version":5}]}),
                    ),
                ),
                ("GET /v1/sync/pull?cursor=before", None, None),
                (
                    "GET /v1/sync/pull?cursor=before",
                    None,
                    Some(json!({"items":[{"seq":5,"scope":"personal",
                    "kind":"playlist","entity_id":playlist,"version":5,"action":"delete"}],
                    "has_more":false,"next_cursor":"after"})),
                ),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(method), "{line}");
                if method.starts_with("GET /v1/sync/pull") {
                    assert!(line.contains("include_releases=true"), "{line}");
                }
                let mut length = 0;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some(value) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        length = value.trim().parse().unwrap();
                    }
                }
                if let Some(expected) = request {
                    let mut request = vec![0; length];
                    reader.read_exact(&mut request).unwrap();
                    assert_eq!(
                        &serde_json::from_slice::<Value>(&request).unwrap(),
                        expected
                    );
                }
                if let Some(reply) = reply {
                    let body = reply.to_string();
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                }
            }
        });
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServerUnreachable)
        );
        assert_eq!(
            serde_json::to_value(listing().await.unwrap()).unwrap()["items"],
            json!([])
        );
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServerUnreachable)
        );
        assert_eq!(
            serde_json::to_value(listing().await.unwrap()).unwrap()["items"],
            json!([])
        );
        update(&state, Uuid::new_v4()).await.unwrap();
        let result: (i64, i64, String) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM outbox), (SELECT count(*) FROM cached_entities), cursor FROM sync_state",
        ).fetch_one(&mut cache.database).await.unwrap();
        assert_eq!(result, (0, 0, "after".to_owned()));
        worker.join().unwrap();
    });
}

#[test]
fn offline_creation_survives_restart_and_lost_ack_until_snapshot() {
    use crate::{
        auth::{offline::tests::signed_grant, Role, SessionReply, User},
        library::playlists,
    };
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };

    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin =
            api::server_url(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let [account, device, playlist, operation, snapshot] =
            std::array::from_fn(|_| Uuid::new_v4());
        let now = UNIX_EPOCH.elapsed().unwrap().as_secs();
        let session = || {
            SessionReply {
                device_id: None,
                desktop_authorized: None,
                user: User {
                    id: account,
                    username: "test".into(),
                    role: Role::User,
                    status: Status::Active,
                    version: 1,
                },
                access_token: "x".repeat(43),
                refresh_token: "y".repeat(43),
                offline_grant: Some(signed_grant(account, device, now, now + 60, 1)),
            }
            .into_session(origin.clone(), device, None)
            .unwrap()
        };
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        *state.lock_session().await = Some(session());
        let input = |title| serde_json::from_value(json!({"id":playlist,"title":title})).unwrap();
        for _ in 0..2 {
            let local = playlists::create_playlist(&state, input("Offline mix"), operation, true)
                .await
                .unwrap();
            assert_eq!(
                serde_json::to_value(local).unwrap()["creation_status"],
                "pending"
            );
        }
        assert!(matches!(
            playlists::create_playlist(&state, input("Other title"), operation, true).await,
            Err(AuthError::SyncConflict)
        ));
        drop(state);
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        *state.lock_session().await = Some(session());
        let listing = || playlists::read_playlist_page(&state, None);
        let page = serde_json::to_value(listing().await.unwrap()).unwrap();
        assert_eq!(page["items"].as_array().unwrap().len(), 1);
        assert_eq!(page["items"][0]["id"], json!(playlist));
        assert_eq!(page["items"][0]["creation_status"], "pending");
        let card = json!({"id":playlist,"title":"Offline mix","revision":1,"item_count":0});
        let expected = json!({"operations":[{"op_id":operation,"local_seq":1,"kind":"playlist_create",
            "entity_id":playlist,"base_version":0,"payload":{"title":"Offline mix"}}]});
        let server = std::thread::spawn(move || {
            for (method, body) in [
                ("POST /v1/sync/push".to_owned(), None),
                (
                    "POST /v1/sync/push".to_owned(),
                    Some(json!({"receipts":[{"op_id":operation,
                    "status":"duplicate","version":1,"current":card}]})),
                ),
                (
                    "POST /v1/sync/snapshots?".to_owned(),
                    Some(json!({"id":snapshot,"snapshot_cursor":"after"})),
                ),
                (
                    format!("GET /v1/sync/snapshots/{snapshot}"),
                    Some(json!({"items":[{"seq":1,
                    "scope":"personal","kind":"playlist","entity_id":playlist,
                    "version":1,"action":"upsert","payload":card}],"has_more":false})),
                ),
                (
                    "GET /v1/sync/pull?cursor=after&".to_owned(),
                    Some(json!({"items":[],"has_more":false,"next_cursor":"caught-up"})),
                ),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with(&method), "{line}");
                let mut length = 0;
                loop {
                    line.clear();
                    reader.read_line(&mut line).unwrap();
                    if line.trim().is_empty() {
                        break;
                    }
                    if let Some((name, value)) = line.split_once(':') {
                        if name.eq_ignore_ascii_case("content-length") {
                            length = value.trim().parse().unwrap();
                        }
                    }
                }
                if method == "POST /v1/sync/push" {
                    let mut bytes = vec![0; length];
                    reader.read_exact(&mut bytes).unwrap();
                    assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), expected);
                }
                if let Some(body) = body {
                    let body = body.to_string();
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                }
            }
        });
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServerUnreachable)
        );
        assert_eq!(
            serde_json::to_value(listing().await.unwrap()).unwrap(),
            page
        );
        update(&state, Uuid::new_v4()).await.unwrap();
        server.join().unwrap();
        let confirmed = serde_json::to_value(listing().await.unwrap()).unwrap();
        assert_eq!(confirmed["items"].as_array().unwrap().len(), 1);
        assert!(confirmed["items"][0].get("creation_status").is_none());
        let mut database =
            open_database(&profile_path(directory.path(), &origin, account).unwrap())
                .await
                .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, i64>("SELECT count(*) FROM outbox")
                .fetch_one(&mut database)
                .await
                .unwrap(),
            0
        );
    });
}

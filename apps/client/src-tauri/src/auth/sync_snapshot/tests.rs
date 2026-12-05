use super::*;
use crate::auth::api;
use serde_json::json;

#[cfg(windows)]
mod convergence;

#[test]
fn offline_deletion_hides_playlist_until_pull_applies_tombstone() {
    use crate::auth::{offline::tests::signed_grant, playlists, Role, SessionReply, User};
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
        let path = profile_path(directory.path(), &origin, account);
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
            "INSERT INTO sync_state (scope,cursor,written_at,include_likes,include_availability)
                     VALUES ('library','before',0,1,1)",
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
        *state.session.lock().await = Some(session());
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
    use crate::auth::{offline::tests::signed_grant, playlists, Role, SessionReply, User};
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
        *state.session.lock().await = Some(session());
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
        *state.session.lock().await = Some(session());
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
        let mut database = open_database(&profile_path(directory.path(), &origin, account))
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

#[test]
fn replay_recovers_lost_receipts_for_playlists_likes_and_availability() {
    use crate::auth::{offline::tests::signed_grant, OfflineAccess, Role, User};
    use std::{
        io::{BufRead, BufReader, Read, Write},
        net::TcpListener,
    };
    use zeroize::Zeroizing;

    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin =
            api::server_url(&format!("http://{}", listener.local_addr().unwrap())).unwrap();
        let (account, playlist, recording) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let items = [Uuid::new_v4(), Uuid::new_v4()];
        let operations = [Uuid::new_v4(), Uuid::new_v4()];
        let (inserted, insertion) = (Uuid::new_v4(), Uuid::new_v4());
        let move_id = Uuid::new_v4();
        let move_payload = json!({"action":"move","item_id":inserted});
        let insert_payload = json!({"action":"insert","item_id":inserted,"recording_id":recording});
        let (other_playlist, other_item, other_operation) =
            (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let [liked, unliked] = std::array::from_fn(|_| Uuid::new_v4());
        let [device, other_device, available, missing] = std::array::from_fn(|_| Uuid::new_v4());
        let report = |key, seq, version, status| {
            json!({"op_id":key,"local_seq":seq,
            "kind":"availability","entity_id":recording,"base_version":version,"payload":{"state":status}})
        };
        let observation = |status| {
            json!({"recording_id":recording,"device_id":device,
            "state":status,"updated_at":"2026-01-01T00:00:00Z"})
        };
        let available_state = observation("available");
        let missing_state = observation("missing");
        let like = |key, seq, version, active| {
            json!({"op_id":key,"local_seq":seq,"kind":"like",
            "entity_id":recording,"base_version":version,"payload":{"active":active}})
        };
        let like_added = json!({"entity_id":recording,"version":3,"active":true,"changed_at":"2026-01-01T00:00:00Z"});
        let like_removed = json!({"entity_id":recording,"version":4,"active":false,"changed_at":"2026-01-02T00:00:00Z"});
        let operation = |key, seq, entity, item, version| {
            json!({
                "op_id":key,"local_seq":seq,"kind":"playlist_item","entity_id":entity,
                "payload":{"action":"remove","item_id":item},"base_version":version
            })
        };
        let first = json!({"operations":[
            operation(operations[0],1,playlist,items[0],1),
            operation(other_operation,4,other_playlist,other_item,1), like(liked,6,0,true),
            report(available,8,0,"available")
        ]});
        let push_insert = json!({"operations":[{"op_id":insertion,"local_seq":3,"kind":"playlist_item",
            "entity_id":playlist,"base_version":3,"payload":insert_payload}]});
        let push_move = json!({"operations":[{"op_id":move_id,"local_seq":5,"kind":"playlist_item",
            "entity_id":playlist,"base_version":4,"payload":move_payload}]});
        let rename = Uuid::new_v4();
        let renamed = json!({"id":playlist,"title":"Studio mix","description":"Studio notes","revision":6,"item_count":1});
        let push_rename = json!({"operations":[{"op_id":rename,"local_seq":11,"kind":"playlist_edit",
            "entity_id":playlist,"base_version":5,"payload":{"title":"Studio mix","description":"Studio notes"}}]});
        let expected = [
            (first.clone(), None),
            (
                first,
                Some(json!({"receipts":[
                    {"op_id":operations[0],"version":2,"status":"duplicate"},
                    {"op_id":other_operation,"status":"conflict","code":"SYNC_CONFLICT","version":2},
                    {"op_id":liked,"version":3,"status":"duplicate","current":like_added},
                    {"op_id":available,"version":1,"status":"duplicate","current":available_state}
                ]})),
            ),
            (
                json!({"operations":[operation(operations[1],2,playlist,items[1],2),
                    like(unliked,7,3,false), report(missing,9,1,"missing")]}),
                Some(
                    json!({"receipts":[{"op_id":operations[1],"version":3,"status":"applied"},
                    {"op_id":unliked,"version":4,"status":"applied","current":like_removed},
                    {"op_id":missing,"version":2,"status":"applied","current":missing_state}]}),
                ),
            ),
            (push_insert.clone(), None),
            (
                push_insert,
                Some(json!({"receipts":[{"op_id":insertion,"version":4,"status":"duplicate"}]})),
            ),
            (push_move.clone(), None),
            (
                push_move,
                Some(json!({"receipts":[{"op_id":move_id,"version":5,"status":"duplicate"}]})),
            ),
            (push_rename.clone(), None),
            (
                push_rename,
                Some(
                    json!({"receipts":[{"op_id":rename,"version":6,"status":"duplicate","current":renamed}]}),
                ),
            ),
        ];
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
        let now = UNIX_EPOCH.elapsed().unwrap().as_secs();
        *state.session.lock().await = Some(Session {
            origin: origin.clone(),
            device,
            access: Zeroizing::new("x".repeat(43)),
            refresh: Zeroizing::new("y".repeat(43)),
            pending_refresh: None,
            offline: OfflineAccess::from_reply(
                None,
                Some(signed_grant(account, device, now, now + 60, 1)),
                account,
                device,
            ),
            user: User {
                id: account,
                username: "test".into(),
                role: Role::User,
                status: Status::Active,
                version: 1,
            },
        });
        let mut cache = Cache::open(&profile_path(directory.path(), &origin, account))
            .await
            .unwrap();
        let mut base = vec![serde_json::from_value(json!({
            "seq":1,"scope":"personal","kind":"playlist","entity_id":playlist,"version":1,"action":"upsert",
            "payload":{"id":playlist,"title":"Mix","revision":1,"item_count":2}
        })).unwrap()];
        for (index, item) in items.iter().enumerate() {
            base.push(serde_json::from_value(json!({
                "seq":index+2,"scope":"personal","kind":"playlist_item","entity_id":item,"version":1,"action":"upsert",
                "payload":{"id":item,"playlist_id":playlist,"recording_id":recording,"position":index}
            })).unwrap());
            sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload) VALUES (?, 'playlist_item', ?, 1, ?)")
                .bind(operations[index].to_string()).bind(playlist.to_string())
                .bind(json!({"action":"remove","item_id":item}).to_string())
                .execute(&mut cache.database).await.unwrap();
        }
        sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload) VALUES (?, 'playlist_item', ?, 1, ?)")
            .bind(insertion.to_string()).bind(playlist.to_string()).bind(insert_payload.to_string())
            .execute(&mut cache.database).await.unwrap();
        sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload) VALUES (?, 'playlist_item', ?, 1, ?)")
            .bind(other_operation.to_string()).bind(other_playlist.to_string())
            .bind(json!({"action":"remove","item_id":other_item}).to_string())
            .execute(&mut cache.database).await.unwrap();
        sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload) VALUES (?, 'playlist_item', ?, 1, ?)")
            .bind(move_id.to_string()).bind(playlist.to_string()).bind(move_payload.to_string())
            .execute(&mut cache.database).await.unwrap();
        base.push(serde_json::from_value(json!({"seq":4,"scope":"catalog","kind":"recording",
            "entity_id":recording,"version":1,"action":"upsert","payload":{"id":recording,"title":"Track"}})).unwrap());
        cache.stage(base).await.unwrap();
        cache.publish("before").await.unwrap();
        crate::auth::likes::enqueue(&mut cache.database, recording, liked, true)
            .await
            .unwrap();
        crate::auth::likes::enqueue(&mut cache.database, recording, unliked, false)
            .await
            .unwrap();
        for (id, reporter, status) in [
            (available, device, "available"),
            (missing, device, "missing"),
            (Uuid::new_v4(), other_device, "available"),
        ] {
            sqlx::query("INSERT INTO outbox (op_id,kind,entity_id,base_version,payload) VALUES (?, 'availability', ?, 0, ?)")
                .bind(id.to_string()).bind(format!("{reporter}/{recording}"))
                .bind(json!({"state":status}).to_string())
                .execute(&mut cache.database).await.unwrap();
        }
        {
            let current = state.session.lock().await;
            let result = outbox::edit_metadata(
                &state,
                current.as_ref().unwrap(),
                playlist,
                rename,
                1,
                outbox::MetadataPatch {
                    title: Some("Studio mix".into()),
                    description: Some("Studio notes".into()),
                },
            )
            .await
            .unwrap();
            let card = serde_json::to_value(result).unwrap();
            assert_eq!(card["title"], "Studio mix");
            assert_eq!(card["description"], "Studio notes");
            assert_eq!(card["metadata_status"], "pending");
        }
        let worker = std::thread::spawn(move || {
            for (request, ack) in expected {
                let (mut stream, _) = listener.accept().unwrap();
                let mut reader = BufReader::new(&stream);
                let mut line = String::new();
                reader.read_line(&mut line).unwrap();
                assert!(line.starts_with("POST /v1/sync/push "));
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
                let mut bytes = vec![0; length];
                reader.read_exact(&mut bytes).unwrap();
                assert_eq!(serde_json::from_slice::<Value>(&bytes).unwrap(), request);
                if let Some(ack) = ack {
                    let body = ack.to_string();
                    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
                }
            }
            let latest = json!({"items":[{"seq":5,"scope":"personal","kind":"playlist","entity_id":playlist,"version":6,
                "action":"upsert","payload":renamed},
                {"seq":6,"scope":"personal","kind":"like","entity_id":recording,"version":4,"action":"upsert","payload":like_removed},
                {"seq":7,"scope":"personal","kind":"availability","entity_id":recording,
                    "version":2,"action":"upsert","payload":missing_state}],
                "has_more":false,"next_cursor":"after"});
            for (status, body) in [
                (
                    "503 Service Unavailable",
                    json!({"code":"SERVICE_UNAVAILABLE"}),
                ),
                ("200 OK", latest),
            ] {
                let (mut stream, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(&stream).lines();
                assert!(lines
                    .next()
                    .unwrap()
                    .unwrap()
                    .starts_with("GET /v1/sync/pull?cursor=before"));
                for line in lines {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                let body = body.to_string();
                write!(stream, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
            }
            let (mut stream, _) = listener.accept().unwrap();
            let mut lines = BufReader::new(&stream).lines();
            assert!(lines
                .next()
                .unwrap()
                .unwrap()
                .starts_with(&format!("GET /v1/me/playlists/{playlist}/items?version=6")));
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let body = json!({"items":[{"id":inserted,"recording_id":recording,"position":0}]})
                .to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServerUnreachable)
        );
        let pending: i64 =
            sqlx::query_scalar("SELECT count(*) FROM outbox WHERE state = 'pending'")
                .fetch_one(&mut cache.database)
                .await
                .unwrap();
        assert_eq!(pending, 11);
        cache = Cache::open(&profile_path(directory.path(), &origin, account))
            .await
            .unwrap();
        let local: (String, String) = sqlx::query_as(
            "SELECT json_extract(payload,'$.title'), json_extract(payload,'$.description')
             FROM playlist_cards WHERE entity_id = ?",
        )
        .bind(playlist.to_string())
        .fetch_one(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(local, ("Studio mix".into(), "Studio notes".into()));
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServerUnreachable)
        );
        let pending_insert: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM outbox WHERE op_id = ? AND state = 'pending' AND base_version = 3",
        )
        .bind(insertion.to_string())
        .fetch_one(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(pending_insert, 1);
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServerUnreachable)
        );
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServerUnreachable)
        );
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::ServiceUnavailable)
        );
        let (acknowledged, visible): (i64, i64) = sqlx::query_as(
            "SELECT (SELECT count(*) FROM outbox WHERE state = 'acknowledged'), (SELECT count(*) FROM visible_playlist_items)",
        ).fetch_one(&mut cache.database).await.unwrap();
        assert_eq!((acknowledged, visible), (9, 1));
        assert_eq!(
            update(&state, Uuid::new_v4()).await,
            Err(AuthError::OutboxConflict)
        );
        let (remaining, cursor): (i64, String) =
            sqlx::query_as("SELECT (SELECT count(*) FROM outbox), cursor FROM sync_state")
                .fetch_one(&mut cache.database)
                .await
                .unwrap();
        assert_eq!((remaining, cursor), (2, "after".to_owned()));
        let foreign: String =
            sqlx::query_scalar("SELECT entity_id FROM outbox WHERE kind = 'availability'")
                .fetch_one(&mut cache.database)
                .await
                .unwrap();
        assert_eq!(foreign, format!("{other_device}/{recording}"));
        let visible: Vec<String> =
            sqlx::query_scalar("SELECT entity_id FROM visible_playlist_items")
                .fetch_all(&mut cache.database)
                .await
                .unwrap();
        assert_eq!(visible, [inserted.to_string()]);
        let metadata: (String, String, Option<String>) = sqlx::query_as(
            "SELECT json_extract(payload,'$.title'), json_extract(payload,'$.description'),
            json_extract(payload,'$.metadata_status') FROM playlist_cards WHERE entity_id = ?",
        )
        .bind(playlist.to_string())
        .fetch_one(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(metadata, ("Studio mix".into(), "Studio notes".into(), None));
        worker.join().unwrap();
    });
}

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
            "POST /v1/sync/snapshots?include_likes=true&include_availability=true";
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

#[test]
fn pull_page_updates_cache_and_checkpoint_together() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let mut cache = Cache::open(&directory.path().join("cache.sqlite"))
            .await
            .unwrap();
        let old = row(1, "Old");
        let id = old.entity_id;
        cache.stage(vec![old]).await.unwrap();
        cache.publish("old-cursor").await.unwrap();
        let change = pull::Change {
            seq: 40,
            scope: "catalog".into(),
            kind: "recording".into(),
            entity_id: id,
            version: 2,
            action: "upsert".into(),
            payload: Some(json!({"title":"New"}).as_object().unwrap().clone()),
        };
        let report = pull::Change {
            seq: 41,
            scope: "personal".into(),
            kind: "availability".into(),
            entity_id: id,
            version: 1,
            action: "upsert".into(),
            payload: Some(
                json!({
                    "recording_id": id, "device_id": Uuid::new_v4(),
                    "state": "available", "updated_at": "2026-01-01T00:00:00Z"
                })
                .as_object()
                .unwrap()
                .clone(),
            ),
        };
        let page = [
            pull::Update::from_change(change).unwrap(),
            pull::Update::from_change(report).unwrap(),
        ];
        let availability_count = "SELECT count(*) FROM cached_entities WHERE kind = 'availability'";
        sqlx::query(
            "CREATE TRIGGER reject_cursor BEFORE UPDATE ON sync_state
                     BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(
            pull::apply(&mut cache.database, "old-cursor", "new-cursor", &page).await,
            Err(AuthError::SyncStorageUnavailable)
        );
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(availability_count)
                .fetch_one(&mut cache.database)
                .await
                .unwrap(),
            0
        );
        sqlx::query("DROP TRIGGER reject_cursor")
            .execute(&mut cache.database)
            .await
            .unwrap();
        pull::apply(&mut cache.database, "old-cursor", "new-cursor", &page)
            .await
            .unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("New".to_owned(), "new-cursor".to_owned())
        );
        assert_eq!(
            pull::apply(&mut cache.database, "old-cursor", "replayed-cursor", &page).await,
            Err(AuthError::SyncConflict)
        );
        assert_eq!(
            visible(&mut cache).await,
            ("New".to_owned(), "new-cursor".to_owned())
        );
        assert_eq!(
            sqlx::query_scalar::<_, i64>(availability_count)
                .fetch_one(&mut cache.database)
                .await
                .unwrap(),
            1
        );
    });
}

#[test]
fn malformed_availability_cannot_enter_the_cache() {
    let recording = Uuid::new_v4();
    let payload = json!({
        "recording_id":recording, "device_id":Uuid::new_v4(), "state":"available",
        "updated_at":"2026-01-01T00:00:00Z"
    });
    for (field, invalid) in [
        ("recording_id", json!(Uuid::new_v4())),
        ("device_id", json!("invalid")),
        ("state", json!("queued")),
        ("updated_at", json!("")),
        ("path", json!("private")),
    ] {
        let mut malformed = payload.clone();
        malformed[field] = invalid;
        assert_eq!(
            upsert_key("availability", recording, 1, malformed.as_object().unwrap()),
            Err(AuthError::UnexpectedResponse)
        );
    }
}

fn row(seq: u32, title: &str) -> SnapshotRow {
    let id = Uuid::new_v4();
    serde_json::from_value(json!({
        "seq": seq, "scope":"catalog", "kind":"recording", "entity_id":id,
        "version":1, "action":"upsert", "payload":{"id":id,"title":title}
    }))
    .unwrap()
}

#[test]
fn availability_conflict_migration_recovers_only_a_known_different_version() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut previous = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        MIGRATIONS.run_to(10, &mut previous).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO cached_entities VALUES ('availability', 'device/reported', 3, '{}');
             INSERT INTO outbox (kind, entity_id, op_id, base_version, payload, state) VALUES
                ('availability', 'device/reported', 'stale', 1, '{}', 'conflict'),
                ('availability', 'device/unknown', 'unknown', 0, '{}', 'conflict'),
                ('like', 'recording', 'like', 1, '{}', 'conflict');",
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();
        let mut database = open_database(&path).await.unwrap();
        let saved: Vec<(String, Option<i64>)> =
            sqlx::query_as("SELECT op_id, conflict_revision FROM outbox ORDER BY local_seq")
                .fetch_all(&mut database)
                .await
                .unwrap();
        assert_eq!(
            saved,
            [
                ("stale".into(), Some(3)),
                ("unknown".into(), None),
                ("like".into(), None)
            ]
        );
    });
}

#[test]
fn legacy_checkpoint_migration_keeps_the_cached_library_and_outbox() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut previous = SqliteConnection::connect_with(
            &SqliteConnectOptions::new()
                .filename(&path)
                .create_if_missing(true),
        )
        .await
        .unwrap();
        MIGRATIONS.run_to(6, &mut previous).await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO sync_state VALUES ('library', 'legacy', 42);
             INSERT INTO cached_entities VALUES ('playlist', 'playlist', 2, '{}');
             INSERT INTO outbox (op_id,kind,entity_id,base_version,payload)
             VALUES ('operation','playlist_item','playlist',2,'{}');",
        )
        .execute(&mut previous)
        .await
        .unwrap();
        previous.close().await.unwrap();
        let mut database = open_database(&path).await.unwrap();
        let saved: (String, i64, bool, bool, i64, i64) = sqlx::query_as(
            "SELECT cursor, written_at, include_likes, include_availability, (SELECT count(*) FROM cached_entities),
                    (SELECT count(*) FROM outbox) FROM sync_state",
        )
        .fetch_one(&mut database)
        .await
        .unwrap();
        assert_eq!(saved, ("legacy".into(), 42, false, false, 1, 1));
    });
}

#[test]
fn snapshots_replace_the_cache_and_cursor_only_after_all_pages_succeed() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("cache.sqlite");
        let mut cache = Cache::open(&path).await.unwrap();
        cache.stage(vec![row(1, "Old")]).await.unwrap();
        cache.publish("old-cursor").await.unwrap();
        sqlx::raw_sql(
            "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
             VALUES ('local operation', 'playlist_item', 'playlist', 1, '{}');",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        drop(cache);

        let mut download = Cache::open(&path).await.unwrap();
        download.stage(vec![row(1, "Partial")]).await.unwrap();
        let recording = Uuid::new_v4();
        let malformed_like: SnapshotRow = serde_json::from_value(json!({
            "seq":2,"scope":"personal","kind":"like","entity_id":recording,
            "version":1,"action":"upsert","payload":{"entity_id":recording,"active":false,
            "version":2,"changed_at":"2026-01-02T00:00:00Z"}
        }))
        .unwrap();
        assert_eq!(
            download.stage(vec![malformed_like]).await,
            Err(AuthError::UnexpectedResponse)
        );
        assert_eq!(
            download.stage(vec![row(3, "Missing page")]).await,
            Err(AuthError::UnexpectedResponse)
        );
        drop(download);
        let mut cache = Cache::open(&path).await.unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );

        cache.stage(vec![row(1, "New")]).await.unwrap();
        sqlx::query(
            "CREATE TRIGGER reject_cursor BEFORE UPDATE ON sync_state
                     BEGIN SELECT RAISE(ABORT, 'test write failure'); END",
        )
        .execute(&mut cache.database)
        .await
        .unwrap();
        assert_eq!(
            cache.publish("new-cursor").await,
            Err(AuthError::SyncStorageUnavailable)
        );
        assert_eq!(
            visible(&mut cache).await,
            ("Old".to_owned(), "old-cursor".to_owned())
        );
        sqlx::query("DROP TRIGGER reject_cursor")
            .execute(&mut cache.database)
            .await
            .unwrap();
        cache.publish("new-cursor").await.unwrap();
        drop(cache);

        let mut cache = Cache::open(&path).await.unwrap();
        assert_eq!(
            visible(&mut cache).await,
            ("New".to_owned(), "new-cursor".to_owned())
        );
        let pending: String = sqlx::query_scalar("SELECT op_id FROM outbox")
            .fetch_one(&mut cache.database)
            .await
            .unwrap();
        assert_eq!(pending, "local operation");
    });
}

async fn visible(cache: &mut Cache) -> (String, String) {
    sqlx::query_as("SELECT json_extract(payload, '$.title'), cursor FROM cached_entities CROSS JOIN sync_state WHERE kind = 'recording'")
        .fetch_one(&mut cache.database).await.unwrap()
}

#[test]
fn local_snapshot_path_is_scoped_to_account_and_server() {
    let first = api::server_url("https://music.example/").unwrap();
    let second = api::server_url("https://music.example/another").unwrap();
    let account = Uuid::new_v4();
    let path = profile_path(Path::new("root"), &first, account);
    assert_eq!(path, profile_path(Path::new("root"), &first, account));
    assert_ne!(path, profile_path(Path::new("root"), &second, account));
    assert_ne!(
        path,
        profile_path(Path::new("root"), &first, Uuid::new_v4())
    );
}

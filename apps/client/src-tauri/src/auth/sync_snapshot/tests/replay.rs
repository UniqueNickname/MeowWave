use super::*;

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
                    cover: None,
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

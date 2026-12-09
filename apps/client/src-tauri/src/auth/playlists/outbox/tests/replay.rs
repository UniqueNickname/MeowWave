use super::*;

#[test]
fn replay_blocks_later_edits_until_an_insertion_conflict_is_cancelled() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("sync.sqlite");
        let mut database = open_database(&path).await.unwrap();
        let (playlist, item, account) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
        let operation = Uuid::new_v4();
        sqlx::query(
            "INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
                         VALUES (?, 'playlist_item', ?, 1, ?), (?, 'playlist_item', ?, 1, ?)",
        )
        .bind(operation.to_string())
        .bind(playlist.to_string())
        .bind(json!({"action":"insert","item_id":item,"recording_id":Uuid::new_v4()}).to_string())
        .bind(Uuid::new_v4().to_string())
        .bind(playlist.to_string())
        .bind(json!({"action":"remove","item_id":Uuid::new_v4()}).to_string())
        .execute(&mut database)
        .await
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        let state = AuthClient::new(directory.path().to_owned()).unwrap();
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
        let server = std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            drop(listener);
            let mut lines = BufReader::new(&stream).lines();
            assert!(lines
                .next()
                .unwrap()
                .unwrap()
                .starts_with("POST /v1/sync/push "));
            for line in lines {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            let body = json!({"receipts":[{"op_id":operation,"status":"conflict","code":"SYNC_CONFLICT"}]}).to_string();
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).unwrap();
        });
        assert!(replay(&state, &mut database, &origin, account)
            .await
            .unwrap());
        server.join().unwrap();
        drop(database);
        let mut database = open_database(&path).await.unwrap();
        assert!(replay(&state, &mut database, &origin, account)
            .await
            .unwrap());
        let states: Vec<String> = sqlx::query_scalar("SELECT state FROM outbox ORDER BY local_seq")
            .fetch_all(&mut database)
            .await
            .unwrap();
        assert_eq!(states, ["conflict", "pending"]);
        let conflicts = read_conflicts(&mut database).await.unwrap();
        assert_eq!(conflicts[0].action, "insert");
        resolve(&mut database, operation, None).await.unwrap();
        assert!(read_conflicts(&mut database).await.unwrap().is_empty());
    });
}

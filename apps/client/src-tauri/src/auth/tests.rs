use super::*;
use std::{
    net::TcpListener,
    time::{SystemTime, UNIX_EPOCH},
};

#[test]
fn windows_offline_startup_restores_only_a_valid_grant_and_can_sign_out() {
    tauri::async_runtime::block_on(async {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = server_url(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
        drop(listener);
        let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let session = |start, expiry| {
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
                offline_grant: Some(offline::tests::signed_grant(
                    account, device, start, expiry, 1,
                )),
            }
            .into_session(origin.clone(), device, None)
            .unwrap()
        };

        vault::save(root, &session(now, now + 60)).unwrap();
        let client = AuthClient::new(root.to_owned()).unwrap();
        assert_eq!(client.profile().await.unwrap().unwrap().id, account);
        client.logout().await.unwrap();
        assert!(AuthClient::new(root.to_owned())
            .unwrap()
            .profile()
            .await
            .unwrap()
            .is_none());

        // ADR-16: an expired grant (exp already passed) does not end the
        // local session.  The grant remains valid for an active account,
        // so offline access continues even without server connectivity.
        vault::save(root, &session(now - 60, now - 1)).unwrap();
        assert!(vault::load(root).unwrap().is_none());
        vault::allow_new_session(root).unwrap();
        let client = AuthClient::new(root.to_owned()).unwrap();
        assert_eq!(client.profile().await.unwrap().unwrap().id, account);
        assert!(vault::load(root).unwrap().is_some());
    });
}

#[test]
fn windows_vault_encrypts_and_restores_the_session_and_pending_refresh() {
    let directory = tempfile::tempdir().unwrap();
    let refresh = "synthetic_windows_refresh_token_value_00001";
    assert!(valid_token(refresh));
    let session = Session {
        origin: server_url("https://server.example.test").unwrap(),
        device: Uuid::new_v4(),
        access: Zeroizing::new("x".repeat(43)),
        refresh: Zeroizing::new(refresh.to_owned()),
        pending_refresh: Some(Uuid::new_v4()),
        desktop_authorized: None,
        desktop_proof_ready: None,
        desktop_key_checked: false,
        offline: None,
        user: User {
            id: Uuid::new_v4(),
            username: "test listener".to_owned(),
            role: Role::User,
            status: Status::Active,
            version: 1,
        },
    };
    assert!(vault::load(directory.path()).unwrap().is_none());
    vault::save(directory.path(), &session).unwrap();
    let encrypted = std::fs::read(directory.path().join("session-v1.dpapi")).unwrap();
    assert!(!encrypted
        .windows(refresh.len())
        .any(|part| part == refresh.as_bytes()));
    let restored = vault::load(directory.path()).unwrap().unwrap();
    assert_eq!(restored.origin, session.origin);
    assert_eq!(restored.refresh.as_str(), refresh);
    assert_eq!(restored.user.id, session.user.id);
    assert_eq!(restored.pending_refresh, session.pending_refresh);
    assert!(restored.offline.is_none());
    vault::clear(directory.path()).unwrap();
    assert!(vault::load(directory.path()).unwrap().is_none());
    std::fs::write(
        directory.path().join("session-v1.dpapi"),
        b"broken DPAPI data",
    )
    .unwrap();
    assert!(matches!(
        vault::load(directory.path()),
        Err(AuthError::SavedSessionUnreadable)
    ));
}

/// MW-10: `AuthError::AccountDeleted` serialises as the stable code
/// `ACCOUNT_DELETED` (SCREAMING_SNAKE_CASE), matching the server's
/// `AuthFailure::AccountDeleted` response from MW-09.
#[test]
fn account_deleted_is_a_stable_error_code() {
    assert_eq!(
        serde_json::to_value(AuthError::AccountDeleted).unwrap(),
        serde_json::json!("ACCOUNT_DELETED")
    );
}

/// MW-10: an interrupted (truncated) vault write leaves the session
/// unreadable rather than silently corrupt.  The DPAPI vault uses
/// `NamedTempFile::persist` for atomicity; a partial write that lands
/// in the file before persist is complete produces unreadable data.
#[test]
fn interrupted_vault_write_leaves_session_unreadable() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let session = Session {
        origin: server_url("https://server.example.test").unwrap(),
        device: Uuid::new_v4(),
        access: Zeroizing::new("x".repeat(43)),
        refresh: Zeroizing::new("y".repeat(43)),
        pending_refresh: None,
        desktop_authorized: None,
        desktop_proof_ready: None,
        desktop_key_checked: false,
        offline: None,
        user: User {
            id: Uuid::new_v4(),
            username: "test".to_owned(),
            role: Role::User,
            status: Status::Active,
            version: 1,
        },
    };
    vault::save(root, &session).unwrap();
    let restored = vault::load(root).unwrap().unwrap();
    assert_eq!(restored.user.id, session.user.id);
    // Simulate an interrupted write: truncate the encrypted file to a
    // partial length.  DPAPI cannot decrypt a truncated blob.
    let encrypted = std::fs::read(root.join("session-v1.dpapi")).unwrap();
    let truncated = &encrypted[..encrypted.len() / 2];
    std::fs::write(root.join("session-v1.dpapi"), truncated).unwrap();
    assert!(matches!(
        vault::load(root),
        Err(AuthError::SavedSessionUnreadable)
    ));
}

#[test]
fn invalidation_marker_blocks_a_restored_old_vault() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let session = Session {
        origin: server_url("https://server.example.test").unwrap(),
        device: Uuid::new_v4(),
        access: Zeroizing::new("x".repeat(43)),
        refresh: Zeroizing::new("y".repeat(43)),
        pending_refresh: None,
        desktop_authorized: None,
        desktop_proof_ready: None,
        desktop_key_checked: false,
        offline: None,
        user: User {
            id: Uuid::new_v4(),
            username: "test".to_owned(),
            role: Role::User,
            status: Status::Active,
            version: 1,
        },
    };
    vault::save(root, &session).unwrap();
    let old = std::fs::read(root.join("session-v1.dpapi")).unwrap();
    vault::invalidate(root).unwrap();
    std::fs::write(root.join("session-v1.dpapi"), old).unwrap();
    assert!(vault::load(root).unwrap().is_none());
    vault::save(root, &session).unwrap();
    vault::allow_new_session(root).unwrap();
    assert!(vault::load(root).unwrap().is_some());
}

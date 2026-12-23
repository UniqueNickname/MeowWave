use super::*;
use crate::android_account_core::{tests::FakeIo, AccountView};
use serde_json::{json, Value};

fn response() -> Value {
    json!({"grant": {
        "ticket": format!("mw-storage-v1.payload.{}", "a".repeat(86)),
        "endpoint": "https://storage.example.test:8443/",
        "object_key": "a".repeat(64), "size_bytes": 1000,
        "duration_ms": 1000, "mime_type": "audio/flac", "expires_at_ms": 10000
    }})
}

fn login(io: &FakeIo) -> PlaybackProfile {
    let core = AccountCore(io);
    assert!(matches!(core.status().unwrap(), AccountView::SignedOut));
    let profile = PlaybackProfile {
        server: Uuid::new_v4(),
        account: Uuid::new_v4(),
    };
    io.identity(profile.server);
    io.reply(200, io.session(profile.account, false, 1, 'A'));
    core.login("https://music.example.test/", "User", "ValidPassword123")
        .unwrap();
    profile
}

fn verify_online(io: &FakeIo, p: PlaybackProfile) {
    io.identity(p.server);
    io.reply(
        200,
        json!({"id": p.account,"username":"Listener","status":"active"}),
    );
}

#[test]
fn ticket_is_profile_scoped_and_only_points_to_storage_object() {
    let io = FakeIo::new();
    let p = login(&io);
    let core = AccountCore(&io);
    assert!(core.playback_profile().ok() == Some(p));
    let wrong = PlaybackProfile {
        account: Uuid::new_v4(),
        ..p
    };
    assert_eq!(
        core.storage_grant(wrong, Uuid::new_v4()).err(),
        Some(AccountError("AUTH_FORBIDDEN"))
    );
    verify_online(&io, p);
    io.reply(200, response());
    let grant = core.storage_grant(p, Uuid::new_v4()).unwrap().unwrap();
    let rendered = serde_json::to_value(grant).unwrap();
    assert_eq!(
        rendered["url"],
        format!(
            "https://storage.example.test:8443/v1/objects/audio/{}",
            "a".repeat(64)
        )
    );
    assert!(rendered.get("access_token").is_none());
    verify_online(&io, p);
    io.reply(200, json!({"grant":null}));
    assert!(core.storage_grant(p, Uuid::new_v4()).unwrap().is_none());
}

#[test]
fn rejects_unsafe_or_malformed_storage_grants() {
    for (field, invalid) in [
        ("endpoint", json!("http://storage.example.test/")),
        ("endpoint", json!("https://127.0.0.1/")),
        ("endpoint", json!("https://storage.example.test/path")),
        ("endpoint", json!("https://user@storage.example.test/")),
        ("object_key", json!("../bad")),
        ("ticket", json!("account-bearer")),
        ("mime_type", json!("text/html")),
        ("size_bytes", json!(0)),
    ] {
        let mut value = response();
        value["grant"][field] = invalid;
        let reply: TicketReply = serde_json::from_value(value).unwrap();
        assert_eq!(
            reply.grant.map(StorageGrant::try_from).unwrap().err(),
            Some(AccountError::UNEXPECTED),
            "{field}"
        );
    }
}

#[test]
fn renewal_rechecks_identity_and_revocation_clears_session() {
    let io = FakeIo::new();
    let p = login(&io);
    let core = AccountCore(&io);
    verify_online(&io, p);
    io.reply(401, json!({"code":"AUTH_SESSION_EXPIRED"}));
    io.reply(200, io.session(p.account, false, 1, 'B'));
    io.reply(200, response());
    assert!(core.storage_grant(p, Uuid::new_v4()).unwrap().is_some());
    io.identity(p.server);
    io.reply(401, json!({"code":"DEVICE_REVOKED"}));
    assert_eq!(
        core.storage_grant(p, Uuid::new_v4()).err(),
        Some(AccountError("DEVICE_REVOKED"))
    );
    assert_eq!(
        core.playback_profile().err(),
        Some(AccountError::SIGNED_OUT)
    );
}

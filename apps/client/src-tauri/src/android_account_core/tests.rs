use std::{cell::RefCell, collections::VecDeque};

use super::*;
use crate::offline_access::tests::signed_grant;

type RecordedCall = (String, Option<String>, Option<Value>);

pub(super) struct FakeIo {
    stored: RefCell<Option<String>>,
    pub(super) calls: RefCell<Vec<RecordedCall>>,
    replies: RefCell<VecDeque<Result<HttpReply>>>,
}

impl FakeIo {
    pub(super) fn new() -> Self {
        Self {
            stored: RefCell::new(None),
            calls: RefCell::new(Vec::new()),
            replies: RefCell::new(VecDeque::new()),
        }
    }
    pub(super) fn reply(&self, status: u16, body: Value) {
        self.replies.borrow_mut().push_back(Ok(HttpReply {
            status,
            body: body.to_string(),
        }));
    }
    pub(super) fn error(&self, code: AccountError) {
        self.replies.borrow_mut().push_back(Err(code));
    }
    pub(super) fn identity(&self, server: Uuid) {
        self.reply(200, json!({"server_id":server}));
    }
    pub(super) fn installation(&self) -> Uuid {
        AccountFile::parse(self.stored.borrow().as_ref().unwrap())
            .unwrap()
            .installation
    }
    pub(super) fn session(&self, account: Uuid, desktop: bool, key: u8, access: char) -> Value {
        let device = Uuid::new_v5(
            &self.installation(),
            format!("meowwave/android\0{account}").as_bytes(),
        );
        json!({
            "user":{"id":account,"username":"Listener","status":"active","role":"admin"},
            "device_id":device,"desktop_authorized":desktop,
            "access_token":access.to_string().repeat(43),"refresh_token":"R".repeat(43),
            "offline_grant":signed_grant(account,device,100,200,key),
        })
    }
}
impl AccountIo for FakeIo {
    fn purge_profile(&self, _: Uuid, _: Uuid) -> Result<()> {
        Ok(())
    }
    fn read(&self) -> Result<VaultRead> {
        Ok(VaultRead {
            value: self.stored.borrow().clone(),
            device_name: "Galaxy A51".into(),
        })
    }
    fn write(&self, value: &str) -> Result<()> {
        self.stored.replace(Some(value.to_string()));
        Ok(())
    }
    fn request(
        &self,
        _: &str,
        url: &Url,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> Result<HttpReply> {
        self.calls
            .borrow_mut()
            .push((url.to_string(), bearer.map(str::to_owned), body.cloned()));
        self.replies
            .borrow_mut()
            .pop_front()
            .expect("unexpected request")
    }
}

fn qr(server: Uuid) -> String {
    json!({"version":1,"server_url":"https://music.example.test/","server_id":server,"challenge":"Q".repeat(43)}).to_string()
}

#[test]
fn rejects_cleartext_loopback_credentials_and_invalid_qr_without_network() {
    let io = FakeIo::new();
    let core = AccountCore(&io);
    for invalid in [
        "http://music.example.test/",
        "https://127.0.0.1/",
        "https://[::1]/",
        "https://[::ffff:127.0.0.1]/",
        "https://localhost./",
        "https://example.localhost/",
        "https://user:pass@example.test/",
        "https://example.test/?q=x",
        "https://example.test/#x",
    ] {
        assert_eq!(
            core.login(invalid, "User", "ValidPassword123").err(),
            Some(AccountError::INVALID_URL)
        );
    }
    assert_eq!(
        core.scan(Some("not a QR")).err(),
        Some(AccountError::INVALID_QR)
    );
    assert!(io.calls.borrow().is_empty());
}

#[test]
fn manual_login_preserves_installation_and_never_exports_secrets() {
    let io = FakeIo::new();
    let core = AccountCore(&io);
    assert!(matches!(core.status().unwrap(), AccountView::SignedOut));
    let installation = io.installation();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'A'));
    let view = core
        .login("https://music.example.test/", "User", "ValidPassword123")
        .unwrap();
    let rendered = serde_json::to_string(&view).unwrap();
    assert!(rendered.contains(&account.to_string()));
    assert!(
        !rendered.contains("access_token")
            && !rendered.contains("refresh_token")
            && !rendered.contains("offline_grant")
    );
    let calls = io.calls.borrow();
    assert_eq!(
        calls[1].2.as_ref().unwrap()["device"]["installation_id"],
        json!(installation)
    );
    assert!(calls[1].2.as_ref().unwrap()["device"]
        .get("origin")
        .is_none());
    drop(calls);
    // Cold start with a valid signed, technically expired grant is still offline-readable.
    io.error(AccountError("SERVER_UNREACHABLE"));
    assert!(matches!(
        AccountCore(&io).status().unwrap(),
        AccountView::SignedIn { offline: true, .. }
    ));
    io.identity(server);
    io.reply(401, json!({"code":"DEVICE_REVOKED"}));
    assert_eq!(core.status().err(), Some(AccountError("DEVICE_REVOKED")));
    assert!(matches!(core.status().unwrap(), AccountView::SignedOut));
    assert_eq!(io.installation(), installation);
}

#[test]
fn refuses_desktop_session_and_mismatched_qr_server() {
    let io = FakeIo::new();
    let core = AccountCore(&io);
    core.status().unwrap();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    io.identity(server);
    io.reply(200, io.session(account, true, 1, 'A'));
    assert_eq!(
        core.login("https://music.example.test/", "User", "ValidPassword123")
            .err(),
        Some(AccountError::UNEXPECTED)
    );
    assert!(matches!(
        core.scan(Some(&qr(server))).unwrap(),
        AccountView::Pairing { code: None, .. }
    ));
    let before = io.calls.borrow().len();
    io.identity(Uuid::new_v4());
    assert_eq!(
        core.claim().err(),
        Some(AccountError("PAIRING_SERVER_MISMATCH"))
    );
    let calls = io.calls.borrow();
    assert_eq!(calls.len(), before + 1);
    assert!(calls.last().unwrap().1.is_none());
    assert!(calls.last().unwrap().2.is_none());
}

#[test]
fn pairing_requires_confirmed_claim_and_reuses_redeem_after_process_restart() {
    let io = FakeIo::new();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    let core = AccountCore(&io);
    let initial = core.scan(Some(&qr(server))).unwrap();
    let visible = serde_json::to_string(&initial).unwrap();
    assert!(!visible.contains("challenge") && !visible.contains("secret"));
    assert!(io.calls.borrow().is_empty());
    assert_eq!(core.poll().err(), Some(AccountError::PENDING));
    io.identity(server);
    io.reply(
        200,
        json!({"state":"claimed","code":"012345","expires_at":"2026-12-23T12:00:00Z"}),
    );
    let claimed = core.claim().unwrap();
    assert!(matches!(claimed, AccountView::Pairing { code:Some(ref code), .. } if code=="012345"));
    io.identity(server);
    io.reply(409, json!({"code":"PAIRING_PENDING"}));
    assert!(matches!(core.poll().unwrap(), AccountView::Pairing { .. }));
    let first = io.calls.borrow().last().unwrap().2.clone().unwrap();
    io.identity(server);
    io.error(AccountError("SERVER_UNREACHABLE"));
    assert_eq!(core.poll().err(), Some(AccountError("SERVER_UNREACHABLE")));
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'A'));
    assert!(
        matches!(AccountCore(&io).poll().unwrap(), AccountView::SignedIn { account_id, .. } if account_id==account)
    );
    let calls = io.calls.borrow();
    assert_eq!(calls.last().unwrap().2.as_ref(), Some(&first));
    assert_eq!(
        calls[1].2.as_ref().unwrap()["claim_secret"],
        first["claim_secret"]
    );
    assert_ne!(first["claim_secret"], first["challenge"]);
    assert!(AccountFile::parse(io.stored.borrow().as_ref().unwrap())
        .unwrap()
        .pairing
        .is_none());
}

#[test]
fn refresh_persists_request_before_network_and_pins_grant_key() {
    let io = FakeIo::new();
    let core = AccountCore(&io);
    core.status().unwrap();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'A'));
    core.login("https://music.example.test/", "User", "ValidPassword123")
        .unwrap();
    io.identity(server);
    io.reply(401, json!({"code":"AUTH_SESSION_EXPIRED"}));
    io.error(AccountError("SERVER_UNREACHABLE"));
    assert!(matches!(
        core.status().unwrap(),
        AccountView::SignedIn { offline: true, .. }
    ));
    let first = io.calls.borrow().last().unwrap().2.clone().unwrap();
    assert_eq!(
        AccountFile::parse(io.stored.borrow().as_ref().unwrap())
            .unwrap()
            .session
            .unwrap()
            .pending_refresh,
        Some(serde_json::from_value(first["request_id"].clone()).unwrap())
    );
    io.identity(server);
    // New key in a refresh reply is untrusted until a fresh login.
    io.reply(200, io.session(account, false, 2, 'B'));
    AccountCore(&io).status().unwrap();
    assert_eq!(io.calls.borrow().last().unwrap().2.as_ref(), Some(&first));
    io.error(AccountError("SERVER_UNREACHABLE"));
    assert_eq!(
        core.status().err(),
        Some(AccountError("SERVER_UNREACHABLE"))
    );
}

#[test]
fn cancel_and_logout_preserve_installation_and_password_reset_requires_new_login() {
    let io = FakeIo::new();
    let core = AccountCore(&io);
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    core.scan(Some(&qr(server))).unwrap();
    let installation = io.installation();
    assert!(matches!(core.cancel().unwrap(), AccountView::SignedOut));
    assert!(io.calls.borrow().is_empty());
    io.identity(server);
    let mut restricted = io.session(account, false, 1, 'A');
    restricted["user"]["status"] = json!("must_change_password");
    restricted["offline_grant"] = Value::Null;
    io.reply(200, restricted);
    assert!(matches!(
        core.login("https://music.example.test/", "User", "ValidPassword123")
            .unwrap(),
        AccountView::SignedIn {
            must_change_password: true,
            ..
        }
    ));
    io.identity(server);
    io.reply(
        200,
        json!({"id":account,"username":"Listener","status":"must_change_password"}),
    );
    io.reply(204, Value::Null);
    assert!(matches!(
        core.change_password("ValidPassword123", "NewPassword123")
            .unwrap(),
        AccountView::SignedOut
    ));
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'A'));
    core.login("https://music.example.test/", "User", "NewPassword123")
        .unwrap();
    io.error(AccountError("SERVER_UNREACHABLE"));
    assert!(matches!(core.logout().unwrap(), AccountView::SignedOut));
    assert_eq!(io.installation(), installation);
}

#[test]
fn server_address_change_requires_same_logical_server_and_account_and_sends_no_old_token() {
    let io = FakeIo::new();
    let core = AccountCore(&io);
    core.status().unwrap();
    let (server, account) = (Uuid::new_v4(), Uuid::new_v4());
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'A'));
    core.login("https://old.example.test/", "Listener", "ValidPassword123")
        .unwrap();
    io.identity(Uuid::new_v4());
    let before = io.calls.borrow().len();
    assert_eq!(
        core.change_server("https://new.example.test/", "ValidPassword123")
            .err(),
        Some(AccountError("PAIRING_SERVER_MISMATCH"))
    );
    assert_eq!(io.calls.borrow().len(), before + 1);
    assert!(io.calls.borrow().last().unwrap().1.is_none());
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'B'));
    let next = core
        .change_server("https://new.example.test/", "ValidPassword123")
        .unwrap();
    let view = serde_json::to_value(next).unwrap();
    assert_eq!(view["server_url"], "https://new.example.test/");
    assert_eq!(view["account_id"], json!(account));
    let calls = io.calls.borrow();
    let login = calls.last().unwrap();
    assert!(login.1.is_none());
    assert_eq!(login.2.as_ref().unwrap()["password"], "ValidPassword123");
    assert!(login.2.as_ref().unwrap().get("refresh_token").is_none());
}

#[test]
fn device_view_and_revocation_use_only_current_account_and_never_revoke_self() {
    let io = FakeIo::new();
    let core = AccountCore(&io);
    core.status().unwrap();
    let (server, account, other) = (Uuid::new_v4(), Uuid::new_v4(), Uuid::new_v4());
    io.identity(server);
    io.reply(200, io.session(account, false, 1, 'A'));
    let result = serde_json::to_value(
        core.login(
            "https://music.example.test/",
            "Listener",
            "ValidPassword123",
        )
        .unwrap(),
    )
    .unwrap();
    let device = serde_json::from_value(result["device_id"].clone()).unwrap();
    assert_eq!(
        core.revoke_device(device).err(),
        Some(AccountError("VALIDATION_FAILED"))
    );
    io.identity(server);
    io.reply(
        200,
        json!({"id":account,"username":"Listener","status":"active"}),
    );
    io.reply(200,json!({"items":[{"id":other,"name":"Desktop","platform":"windows","last_seen_at":"2026-12-23"}],"next_cursor":null}));
    let list = serde_json::to_value(core.devices(None).unwrap()).unwrap();
    assert_eq!(list["current_device_id"], json!(device));
    assert_eq!(list["items"][0]["id"], json!(other));
    io.identity(server);
    io.reply(
        200,
        json!({"id":account,"username":"Listener","status":"active"}),
    );
    io.reply(204, Value::Null);
    core.revoke_device(other).unwrap();
    assert!(io
        .calls
        .borrow()
        .last()
        .unwrap()
        .0
        .ends_with(&format!("v1/me/devices/{other}")));
}

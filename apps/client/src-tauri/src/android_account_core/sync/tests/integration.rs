//! Real Server HTTP contract exercised by the Android native core. The test
//! transport maps a typed HTTPS origin to the local Axum fixture ONLY here;
//! Android's platform TLS and Keystore are verified separately in APK CI.
use super::*;
use meowwave_server::{
    auth::{auth_router, bootstrap_admin, issue_desktop_enrollment},
    open_database,
};
use reqwest::{Client, Method};
use std::{cell::Cell, net::SocketAddr, time::Duration};

struct RealIo {
    local: StoreTest,
    client: Client,
    origin: Url,
    runtime: tokio::runtime::Handle,
    offline: Cell<bool>,
}

impl RealIo {
    fn send(
        &self,
        method: &str,
        url: &Url,
        token: Option<&str>,
        id: Option<Uuid>,
        body: Option<&Value>,
        limit: usize,
    ) -> Result<HttpReply> {
        if self.offline.get() {
            return Err(AccountError("SERVER_UNREACHABLE"));
        }
        assert_eq!(url.scheme(), "https");
        assert_eq!(url.host_str(), Some("mobile.example.test"));
        let mut target = self.origin.clone();
        target.set_path(url.path());
        target.set_query(url.query());
        let client = self.client.clone();
        self.runtime.block_on(async move {
            let mut request =
                client.request(Method::from_bytes(method.as_bytes()).unwrap(), target);
            if let Some(token) = token {
                request = request.bearer_auth(token);
            }
            if let Some(id) = id {
                request = request.header("Idempotency-Key", id.to_string());
            }
            if let Some(body) = body {
                request = request.json(body);
            }
            let response = request
                .send()
                .await
                .map_err(|_| AccountError("SERVER_UNREACHABLE"))?;
            let status = response.status().as_u16();
            let bytes = response
                .bytes()
                .await
                .map_err(|_| AccountError::UNEXPECTED)?;
            if bytes.len() > limit {
                return Err(AccountError::UNEXPECTED);
            }
            let body = String::from_utf8(bytes.to_vec()).map_err(|_| AccountError::UNEXPECTED)?;
            Ok(HttpReply { status, body })
        })
    }

    fn desktop_request(
        &self,
        method: Method,
        path: &str,
        bearer: &str,
        body: Option<Value>,
        id: Option<Uuid>,
    ) -> (u16, Value) {
        self.runtime.block_on(async {
            let mut request = self
                .client
                .request(method, self.origin.join(path).unwrap())
                .bearer_auth(bearer);
            if let Some(body) = body {
                request = request.json(&body);
            }
            if let Some(id) = id {
                request = request.header("Idempotency-Key", id.to_string());
            }
            let response = request.send().await.unwrap();
            let status = response.status().as_u16();
            let bytes = response.bytes().await.unwrap();
            (
                status,
                if bytes.is_empty() {
                    Value::Null
                } else {
                    serde_json::from_slice(&bytes).unwrap()
                },
            )
        })
    }
}

impl AccountIo for RealIo {
    fn purge_profile(&self, server: Uuid, account: Uuid) -> Result<()> {
        self.local.purge_profile(server, account)
    }
    fn read(&self) -> Result<VaultRead> {
        self.local.read()
    }
    fn write(&self, value: &str) -> Result<()> {
        self.local.write(value)
    }
    fn request(
        &self,
        method: &str,
        url: &Url,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> Result<HttpReply> {
        self.send(method, url, bearer, None, body, 64 * 1024)
    }
}
impl SyncIo for RealIo {
    fn sync_request(
        &self,
        method: &str,
        url: &Url,
        token: &str,
        id: Option<Uuid>,
        body: Option<&Value>,
        limit: usize,
    ) -> Result<HttpReply> {
        self.send(method, url, Some(token), id, body, limit)
    }
    fn project(&self, server: Uuid, account: Uuid, action: &str, args: Value) -> Result<Value> {
        self.local.project(server, account, action, args)
    }
}

#[tokio::test]
async fn real_server_pairing_manual_identity_snapshot_and_revocation() {
    let root = tempfile::tempdir().unwrap();
    let database = open_database(&root.path().join("server.sqlite"))
        .await
        .unwrap();
    let password = "synthetic Android integration passphrase";
    bootstrap_admin(&database, "Owner", password).await.unwrap();
    let enrollment = issue_desktop_enrollment(&database, "Owner").await.unwrap();
    // Real storage registry and permission fixture; no bytes are downloaded
    // from an external provider. The issued ticket is the actual Server grant.
    let recording = Uuid::new_v4();
    let node = Uuid::new_v4().to_string();
    let asset = Uuid::new_v4().to_string();
    let digest = "a".repeat(64);
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    sqlx::query("INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision) VALUES (?, 'Track','track','studio',0,1)")
        .bind(recording.to_string()).execute(&database).await.unwrap();
    sqlx::query("INSERT INTO storage_nodes (id,credential_hash,endpoint,generation,last_heartbeat) VALUES (?,zeroblob(32),'https://storage.example.test',1,?)")
        .bind(&node).bind(now).execute(&database).await.unwrap();
    sqlx::query("INSERT INTO audio_assets (id,recording_id,sha256,size_bytes,container,codec,duration_ms,verification_state) VALUES (?,?,?,1000,'flac','flac',1000,'verified')")
        .bind(&asset).bind(recording.to_string()).bind(&digest).execute(&database).await.unwrap();
    sqlx::query("INSERT INTO storage_objects (node_id,object_key,size_bytes,generation,status,verified_at) VALUES (?,?,1000,1,'ready',1)")
        .bind(&node).bind(&digest).execute(&database).await.unwrap();
    sqlx::query("INSERT INTO storage_audio_objects VALUES (?,?,?)")
        .bind(&asset)
        .bind(&node)
        .bind(&digest)
        .execute(&database)
        .await
        .unwrap();
    sqlx::query("INSERT INTO storage_asset_permissions VALUES (?,'audio','synthetic fixture',1)")
        .bind(&asset)
        .execute(&database)
        .await
        .unwrap();

    let router = auth_router(database.clone(), &root.path().join("key"))
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let origin = Url::parse(&format!("http://{}/", listener.local_addr().unwrap())).unwrap();
    let server = tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<SocketAddr>(),
        )
        .await
        .unwrap();
    });
    let client = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(Duration::from_secs(10))
        .build()
        .unwrap();
    let response=client.post(origin.join("v1/auth/login").unwrap()).json(&json!({
        "username":"Owner","password":password,"device":{"id":Uuid::new_v4(),"name":"Desktop","platform":"windows"},
        "desktop_proof":"A".repeat(43),"desktop_enrollment":enrollment.as_str()
    })).send().await.unwrap();
    assert_eq!(response.status(), 200);
    let desktop: Value = response.json().await.unwrap();
    assert_eq!(desktop["desktop_authorized"], true);
    let desktop_token = desktop["access_token"].as_str().unwrap().to_string();
    let account: Uuid = serde_json::from_value(desktop["user"]["id"].clone()).unwrap();
    let runtime = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move||{
        let io=RealIo{local:StoreTest::new(),client,origin,runtime,offline:Cell::new(false)};
        let playlist=Uuid::new_v4();
        let created=io.desktop_request(Method::POST,"v1/me/playlists",&desktop_token,
            Some(json!({"id":playlist,"title":"Integration playlist","description":"Personal snapshot"})),Some(Uuid::new_v4()));
        assert!(matches!(created.0,200|201));
        let created=io.desktop_request(Method::POST,"v1/me/device-pairings",&desktop_token,None,None);
        assert_eq!(created.0,201);
        let pair=created.1;
        let qr=json!({"version":1,"server_url":"https://mobile.example.test/","server_id":pair["server_id"],"challenge":pair["challenge"]}).to_string();
        let core=AccountCore(&io);
        core.scan(Some(&qr)).unwrap();
        let claim=serde_json::to_value(core.claim().unwrap()).unwrap();
        let code=claim["code"].as_str().unwrap();
        assert_eq!(code.len(),6);
        assert!(matches!(core.poll().unwrap(),super::super::super::AccountView::Pairing{..}));
        let approved=io.desktop_request(Method::POST,&format!("v1/me/device-pairings/{}/approve",pair["id"].as_str().unwrap()),&desktop_token,Some(json!({"code":code})),None);
        assert_eq!(approved.0,200);
        let paired=serde_json::to_value(core.poll().unwrap()).unwrap();
        assert_eq!(paired["account_id"],json!(account));
        let device=paired["device_id"].clone();
        // The admin account's mobile bearer must still be personal only.
        let vault=io.read().unwrap().value.unwrap();
        let local=AccountFile::parse(&vault).unwrap();
        let bearer=local.session.as_ref().unwrap().access.as_str();
        assert_eq!(io.desktop_request(Method::GET,"v1/admin/users",bearer,None,None).0,403);

        assert_eq!(core.sync_step().unwrap().state,"syncing");
        let staged=io.local.args.borrow();
        assert!(staged["rows"].as_array().unwrap().iter().any(|row|row["key"]==json!(playlist)&&row["kind"]=="playlist"));
        drop(staged);
        assert_eq!(core.sync_step().unwrap().state,"ready");
        let profile=core.playback_profile().unwrap();
        let grant=serde_json::to_value(core.storage_grant(profile,recording).unwrap().unwrap()).unwrap();
        assert_eq!(grant["url"],format!("https://storage.example.test/v1/objects/audio/{digest}"));
        assert_eq!(grant["size_bytes"],1000);
        assert!(grant["ticket"].as_str().unwrap().starts_with("mw-storage-v1."));
        assert!(core.storage_grant(profile,Uuid::new_v4()).unwrap().is_none());

        // The real server returns applied/duplicate listening receipts without
        // a projection version. A missing version must not poison the outbox.
        let id=Uuid::new_v4();
        let occurred_at="2026-12-23T12:00:00Z";
        io.local.pending.borrow_mut().push(json!({
            "op_id":id,"kind":"listening_event","entity_id":id,"base_version":0,"local_seq":1,
            "payload":{"event_id":id,"attempt_id":Uuid::new_v4(),"recording_id":recording,"seq":1,
                "kind":"start","occurred_at":occurred_at,"played_ms":0,"position_ms":0,
                "ranges":[],"duration_ms":1000,"speed":1,"context":{"kind":"queue"}}
        }));
        io.local.state.borrow_mut()["pending_count"]=json!(1);
        assert_eq!(core.sync_step().unwrap().state,"ready");
        assert!(io.local.pending.borrow().is_empty());

        io.offline.set(true);
        assert!(matches!(AccountCore(&io).status().unwrap(),super::super::super::AccountView::SignedIn{offline:true,..}));
        io.offline.set(false);
        core.logout().unwrap();
        let manual=serde_json::to_value(core.login("https://mobile.example.test/","Owner",password).unwrap()).unwrap();
        assert_eq!(manual["device_id"],device);
        let revoked=io.desktop_request(Method::DELETE,&format!("v1/me/devices/{}", device.as_str().unwrap()),&desktop_token,None,None);
        assert_eq!(revoked.0,204);
        assert!(matches!(core.status(),Err(AccountError("DEVICE_REVOKED"))));
        assert!(matches!(core.status().unwrap(),super::super::super::AccountView::SignedOut));
    }).await.unwrap();
    server.abort();
}

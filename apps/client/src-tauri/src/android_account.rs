use std::sync::{
    atomic::{AtomicU64, Ordering},
    Arc, Mutex,
};

use serde_json::{json, Value};
use tauri::{plugin::PluginHandle, Manager, State, Wry};
use url::Url;
use zeroize::Zeroizing;

use crate::android_account_core::{
    native_reply::NativeReply, AccountCore, AccountError, AccountIo, AccountView, HttpReply,
    Result, VaultRead,
};

struct NativeIo(PluginHandle<Wry>, AtomicU64);

impl NativeIo {
    fn call(&self, command: &str, payload: Value) -> Result<NativeReply> {
        let reply: NativeReply = self
            .0
            .run_mobile_plugin(command, payload)
            .map_err(|_| AccountError::UNEXPECTED)?;
        if let Some(seconds) = reply.retry_after {
            self.1.store(seconds.clamp(1, 3600), Ordering::Relaxed);
        }
        if let Some(error) = reply.error {
            return Err(AccountError::from_code(&error));
        }
        Ok(reply)
    }
}

impl AccountIo for NativeIo {
    fn purge_profile(&self, server: uuid::Uuid, account: uuid::Uuid) -> Result<()> {
        use crate::android_account_core::sync::SyncIo;
        self.project(server, account, "purge", json!({}))?;
        Ok(())
    }
    fn read(&self) -> Result<VaultRead> {
        let mut result = self.call("readAccount", json!({}))?;
        Ok(VaultRead {
            value: result.take_text()?,
            device_name: result.device_name.ok_or(AccountError::VAULT)?,
        })
    }

    fn write(&self, value: &str) -> Result<()> {
        self.call("writeAccount", json!({"value":value}))?;
        Ok(())
    }

    fn request(
        &self,
        method: &str,
        url: &Url,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> Result<HttpReply> {
        let response = self.call(
            "requestAccount",
            json!({
                "method":method, "url":url.as_str(), "bearer":bearer,
                "body":body.map(Value::to_string)
            }),
        )?;
        Ok(HttpReply {
            status: response.status.ok_or(AccountError::UNEXPECTED)?,
            body: response.body.ok_or(AccountError::UNEXPECTED)?,
        })
    }
}

mod playback_bridge;
mod worker;

// Both service JNI and Activity-backed IPC share one credential transaction.
static ACCOUNT_GATE: Mutex<()> = Mutex::new(());
use worker::SyncWorker;

pub(super) struct AndroidAccount {
    io: Arc<Mutex<NativeIo>>,
    sync: Arc<SyncWorker>,
}

pub(super) fn plugin() -> tauri::plugin::TauriPlugin<Wry> {
    tauri::plugin::Builder::new("android-account")
        .setup(|app, api| {
            let handle =
                api.register_android_plugin("app.meowwave.client", "AndroidAccountPlugin")?;
            let io = Arc::new(Mutex::new(NativeIo(handle, AtomicU64::new(0))));
            let sync = Arc::new(SyncWorker::default());
            SyncWorker::start(sync.clone(), io.clone());
            app.manage(AndroidAccount { io, sync });
            Ok(())
        })
        .build()
}

impl AndroidAccount {
    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&NativeIo) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let io = self.io.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let _transaction = ACCOUNT_GATE.lock().map_err(|_| AccountError::VAULT)?;
            let guard = io.lock().map_err(|_| AccountError::VAULT)?;
            operation(&guard)
        })
        .await
        .map_err(|_| AccountError::UNEXPECTED)?
    }
}

#[tauri::command]
pub(super) async fn android_auth_status(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    let result = state.run(|io| AccountCore(io).status()).await;
    if matches!(&result, Ok(AccountView::SignedIn { .. })) {
        state.sync.wake();
    }
    result
}

#[tauri::command]
pub(super) async fn android_auth_login(
    state: State<'_, AndroidAccount>,
    server_url: String,
    username: String,
    password: String,
) -> Result<AccountView> {
    let password = Zeroizing::new(password);
    let result = state
        .run(move |io| AccountCore(io).login(&server_url, &username, &password))
        .await;
    if result.is_ok() {
        state.sync.reset();
    }
    result
}

#[tauri::command]
pub(super) async fn android_auth_scan(
    state: State<'_, AndroidAccount>,
    prompt: String,
) -> Result<AccountView> {
    state
        .run(move |io| {
            let core = AccountCore(io);
            if !matches!(core.status()?, AccountView::SignedOut) {
                return Err(AccountError("AUTH_ALREADY_CONNECTED"));
            }
            let scanned = io
                .call("scanAccount", json!({"prompt":prompt}))?
                .take_text()?
                .map(Zeroizing::new);
            core.scan(scanned.as_deref().map(String::as_str))
        })
        .await
}

#[tauri::command]
pub(super) async fn android_auth_claim(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    state.run(|io| AccountCore(io).claim()).await
}

#[tauri::command]
pub(super) async fn android_auth_poll(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    let result = state.run(|io| AccountCore(io).poll()).await;
    if matches!(&result, Ok(AccountView::SignedIn { .. })) {
        state.sync.reset();
    }
    result
}

#[tauri::command]
pub(super) async fn android_auth_cancel(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    state.run(|io| AccountCore(io).cancel()).await
}

#[tauri::command]
pub(super) async fn android_auth_logout(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    let result = state.run(|io| AccountCore(io).logout()).await;
    if result.is_ok() {
        state.sync.reset();
    }
    result
}

#[tauri::command]
pub(super) async fn android_auth_change_password(
    state: State<'_, AndroidAccount>,
    current_password: String,
    new_password: String,
) -> Result<AccountView> {
    let current_password = Zeroizing::new(current_password);
    let new_password = Zeroizing::new(new_password);
    let result = state
        .run(move |io| AccountCore(io).change_password(&current_password, &new_password))
        .await;
    if result.is_ok() {
        state.sync.reset();
    }
    result
}

impl crate::android_account_core::sync::SyncIo for NativeIo {
    fn sync_request(
        &self,
        method: &str,
        url: &Url,
        token: &str,
        idempotency: Option<uuid::Uuid>,
        body: Option<&Value>,
        limit: usize,
    ) -> Result<HttpReply> {
        let response=self.call("requestAccount",json!({"method":method,"url":url.as_str(),"bearer":token,"idempotency_key":idempotency,"body":body.map(Value::to_string),"limit":limit}))?;
        Ok(HttpReply {
            status: response.status.ok_or(AccountError::UNEXPECTED)?,
            body: response.body.ok_or(AccountError::UNEXPECTED)?,
        })
    }

    fn project(
        &self,
        server: uuid::Uuid,
        account: uuid::Uuid,
        action: &str,
        mut args: Value,
    ) -> Result<Value> {
        args["server"] = json!(server);
        args["account"] = json!(account);
        args["action"] = json!(action);
        let response = self.call("projectAccount", args)?;
        Ok(response.into_projection())
    }
}

#[tauri::command]
pub(super) fn android_sync_status(
    state: State<'_, AndroidAccount>,
) -> Result<Option<crate::android_account_core::sync::SyncView>> {
    state.sync.status()
}

#[tauri::command]
pub(super) fn android_sync_wake(state: State<'_, AndroidAccount>) {
    state.sync.wake();
}

#[tauri::command]
pub(super) async fn android_sync_set_like(
    state: State<'_, AndroidAccount>,
    recording_id: uuid::Uuid,
    active: bool,
) -> Result<crate::android_account_core::sync::LikeView> {
    let result = state
        .run(move |io| AccountCore(io).set_like(recording_id, active))
        .await;
    if result.is_ok() {
        state.sync.wake();
    }
    result
}

#[tauri::command]
pub(super) async fn android_sync_like_state(
    state: State<'_, AndroidAccount>,
    recording_id: uuid::Uuid,
) -> Result<crate::android_account_core::sync::LikeView> {
    state
        .run(move |io| AccountCore(io).like_state(recording_id))
        .await
}

#[tauri::command]
pub(super) async fn android_auth_change_server(
    state: State<'_, AndroidAccount>,
    server_url: String,
    password: String,
) -> Result<AccountView> {
    let password = Zeroizing::new(password);
    let result = state
        .run(move |io| AccountCore(io).change_server(&server_url, &password))
        .await;
    if result.is_ok() {
        state.sync.reset();
    }
    result
}

#[tauri::command]
pub(super) async fn android_auth_devices(
    state: State<'_, AndroidAccount>,
    cursor: Option<String>,
) -> Result<crate::android_account_core::AccountDevices> {
    state
        .run(move |io| AccountCore(io).devices(cursor.as_deref()))
        .await
}

#[tauri::command]
pub(super) async fn android_auth_revoke_device(
    state: State<'_, AndroidAccount>,
    device_id: uuid::Uuid,
) -> Result<()> {
    state
        .run(move |io| AccountCore(io).revoke_device(device_id))
        .await
}

#[tauri::command]
pub(super) async fn android_sync_collection_state(
    state: State<'_, AndroidAccount>,
    kind: crate::android_account_core::sync::CollectionKind,
    entity_id: uuid::Uuid,
) -> Result<crate::android_account_core::sync::LikeView> {
    state
        .run(move |io| AccountCore(io).collection_state(kind, entity_id))
        .await
}

#[tauri::command]
pub(super) async fn android_sync_set_collection(
    state: State<'_, AndroidAccount>,
    kind: crate::android_account_core::sync::CollectionKind,
    entity_id: uuid::Uuid,
    active: bool,
) -> Result<crate::android_account_core::sync::LikeView> {
    let result = state
        .run(move |io| AccountCore(io).set_collection(kind, entity_id, active))
        .await;
    if result.is_ok() {
        state.sync.wake();
    }
    result
}

#[tauri::command]
pub(super) async fn android_sync_playlist_mutate(
    state: State<'_, AndroidAccount>,
    playlist_id: Option<uuid::Uuid>,
    mutation: crate::android_account_core::sync::PlaylistMutation,
) -> Result<crate::android_account_core::sync::PlaylistView> {
    let result = state
        .run(move |io| AccountCore(io).playlist_mutate(playlist_id, mutation))
        .await;
    if result.is_ok() {
        state.sync.wake();
    }
    result
}

#[tauri::command]
pub(super) async fn android_sync_playlist_read(
    state: State<'_, AndroidAccount>,
    playlist_id: uuid::Uuid,
    offset: u32,
    limit: u32,
) -> Result<crate::android_account_core::sync::PlaylistView> {
    state
        .run(move |io| AccountCore(io).playlist_read(playlist_id, offset, limit))
        .await
}

#[tauri::command]
pub(super) async fn android_sync_playlist_list(
    state: State<'_, AndroidAccount>,
    offset: u32,
    limit: u32,
) -> Result<crate::android_account_core::sync::PlaylistList> {
    state
        .run(move |io| AccountCore(io).playlist_list(offset, limit))
        .await
}

#[tauri::command]
pub(super) async fn android_sync_conflicts(
    state: State<'_, AndroidAccount>,
) -> Result<crate::android_account_core::sync::Conflicts> {
    state.run(|io| AccountCore(io).conflicts()).await
}

#[tauri::command]
pub(super) async fn android_sync_discard_conflict(
    state: State<'_, AndroidAccount>,
    stream: crate::android_account_core::sync::ConflictStream,
    entity_id: uuid::Uuid,
) -> Result<crate::android_account_core::sync::SyncView> {
    let result = state
        .run(move |io| AccountCore(io).discard_conflict(stream, entity_id))
        .await;
    if result.is_ok() {
        state.sync.wake();
    }
    result
}

#[tauri::command]
pub(super) async fn android_sync_retry_conflict(
    state: State<'_, AndroidAccount>,
    stream: crate::android_account_core::sync::ConflictStream,
    entity_id: uuid::Uuid,
) -> Result<crate::android_account_core::sync::SyncView> {
    let result = state
        .run(move |io| AccountCore(io).retry_conflict(stream, entity_id))
        .await;
    if result.is_ok() {
        state.sync.wake();
    }
    result
}

#[tauri::command]
pub(super) async fn android_sync_recording(
    state: State<'_, AndroidAccount>,
    recording_id: uuid::Uuid,
) -> Result<crate::android_account_core::sync::RecordingView> {
    state
        .run(move |io| AccountCore(io).recording(recording_id))
        .await
}

#[tauri::command]
pub(super) async fn android_sync_catalog_page(
    state: State<'_, AndroidAccount>,
    kind: crate::android_account_core::sync::CatalogKind,
    after: Option<uuid::Uuid>,
    limit: u32,
) -> Result<crate::android_account_core::sync::CatalogPage> {
    state
        .run(move |io| AccountCore(io).catalog_page(kind, after, limit))
        .await
}

#[tauri::command]
pub(super) async fn android_sync_collection_page(
    state: State<'_, AndroidAccount>,
    kind: crate::android_account_core::sync::LibraryCollection,
    offset: u32,
    limit: u32,
) -> Result<crate::android_account_core::sync::CollectionPage> {
    state
        .run(move |io| AccountCore(io).collection_page(kind, offset, limit))
        .await
}

#[tauri::command]
pub(super) async fn android_browse(
    state: State<'_, AndroidAccount>,
    browse: crate::android_account_core::sync::Browse,
) -> Result<Value> {
    use crate::android_account_core::sync::Browse;
    state
        .run(move |io| {
            let artwork = matches!(browse, Browse::Artwork { .. } | Browse::AlbumArtwork { .. });
            if artwork {
                io.1.store(0, Ordering::Relaxed);
            }
            match AccountCore(io).browse(browse) {
                Err(AccountError("RATE_LIMIT_EXCEEDED")) if artwork => {
                    let seconds = io.1.swap(0, Ordering::Relaxed).clamp(1, 3600);
                    Ok(json!({"artwork":null,"retry_after":seconds}))
                }
                result => result,
            }
        })
        .await
}

#[tauri::command]
pub(super) async fn android_personal(
    state: State<'_, AndroidAccount>,
    request: crate::android_account_core::sync::Personal,
) -> Result<Value> {
    state.run(move |io| AccountCore(io).personal(request)).await
}

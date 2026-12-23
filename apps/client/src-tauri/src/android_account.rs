use std::sync::{Arc, Mutex};

use serde::Deserialize;
use serde_json::{json, Value};
use tauri::{plugin::PluginHandle, Manager, State, Wry};
use url::Url;
use zeroize::Zeroizing;

use crate::android_account_core::{
    AccountCore, AccountError, AccountIo, AccountView, HttpReply, Result, VaultRead,
};

struct NativeIo(PluginHandle<Wry>);

#[derive(Deserialize)]
struct NativeReply {
    error: Option<String>,
    value: Option<String>,
    device_name: Option<String>,
    status: Option<u16>,
    body: Option<String>,
}

impl NativeIo {
    fn call(&self, command: &str, payload: Value) -> Result<NativeReply> {
        let reply: NativeReply = self
            .0
            .run_mobile_plugin(command, payload)
            .map_err(|_| AccountError::UNEXPECTED)?;
        if let Some(error) = reply.error {
            return Err(AccountError::from_code(&error));
        }
        Ok(reply)
    }
}

impl AccountIo for NativeIo {
    fn read(&self) -> Result<VaultRead> {
        let result = self.call("readAccount", json!({}))?;
        Ok(VaultRead {
            value: result.value,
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

pub(super) struct AndroidAccount(Arc<Mutex<NativeIo>>);

pub(super) fn plugin() -> tauri::plugin::TauriPlugin<Wry> {
    tauri::plugin::Builder::new("android-account")
        .setup(|app, api| {
            let handle =
                api.register_android_plugin("app.meowwave.client", "AndroidAccountPlugin")?;
            app.manage(AndroidAccount(Arc::new(Mutex::new(NativeIo(handle)))));
            Ok(())
        })
        .build()
}

impl AndroidAccount {
    async fn run<T: Send + 'static>(
        &self,
        operation: impl FnOnce(&NativeIo) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let io = self.0.clone();
        tauri::async_runtime::spawn_blocking(move || {
            let guard = io.lock().map_err(|_| AccountError::VAULT)?;
            operation(&guard)
        })
        .await
        .map_err(|_| AccountError::UNEXPECTED)?
    }
}

#[tauri::command]
pub(super) async fn android_auth_status(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    state.run(|io| AccountCore(io).status()).await
}

#[tauri::command]
pub(super) async fn android_auth_login(
    state: State<'_, AndroidAccount>,
    server_url: String,
    username: String,
    password: String,
) -> Result<AccountView> {
    let password = Zeroizing::new(password);
    state
        .run(move |io| AccountCore(io).login(&server_url, &username, &password))
        .await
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
                .value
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
    state.run(|io| AccountCore(io).poll()).await
}

#[tauri::command]
pub(super) async fn android_auth_cancel(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    state.run(|io| AccountCore(io).cancel()).await
}

#[tauri::command]
pub(super) async fn android_auth_logout(state: State<'_, AndroidAccount>) -> Result<AccountView> {
    state.run(|io| AccountCore(io).logout()).await
}

#[tauri::command]
pub(super) async fn android_auth_change_password(
    state: State<'_, AndroidAccount>,
    current_password: String,
    new_password: String,
) -> Result<AccountView> {
    let current_password = Zeroizing::new(current_password);
    let new_password = Zeroizing::new(new_password);
    state
        .run(move |io| AccountCore(io).change_password(&current_password, &new_password))
        .await
}

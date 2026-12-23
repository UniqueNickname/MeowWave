//! JNI service entry point, available without a Tauri Activity. Reuses the
//! account core and serializes credential refresh with the existing worker.
use std::cell::RefCell;

use jni::{
    objects::{JObject, JString, JValue},
    sys::jstring,
    JNIEnv,
};
use serde::Deserialize;
use serde_json::{json, Value};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{NativeReply, ACCOUNT_GATE};
use crate::android_account_core::{
    playback::PlaybackProfile, AccountCore, AccountError, AccountIo, HttpReply, Result, VaultRead,
};

struct ServiceIo<'local, 'env> {
    env: RefCell<&'env mut JNIEnv<'local>>,
    bridge: &'env JObject<'local>,
}

impl ServiceIo<'_, '_> {
    fn call(&self, action: &str, payload: Value) -> Result<NativeReply> {
        let mut env = self.env.borrow_mut();
        let data = Zeroizing::new(payload.to_string());
        // Every call releases local refs; background workers may be long lived.
        let result: jni::errors::Result<String> = env.with_local_frame(16, |env| {
            let action = env.new_string(action)?;
            let args = env.new_string(data.as_str())?;
            let reply = env
                .call_method(
                    self.bridge,
                    "dispatch",
                    "(Ljava/lang/String;Ljava/lang/String;)Ljava/lang/String;",
                    &[
                        JValue::Object(action.as_ref()),
                        JValue::Object(args.as_ref()),
                    ],
                )?
                .l()?;
            let reply = JString::from(reply);
            let value: String = env.get_string(&reply)?.into();
            Ok(value)
        });
        let result = result.map_err(|_| {
            let _ = env.exception_clear();
            AccountError::UNEXPECTED
        })?;
        let result = Zeroizing::new(result);
        let reply: NativeReply =
            serde_json::from_str(&result).map_err(|_| AccountError::UNEXPECTED)?;
        if let Some(error) = reply.error {
            return Err(AccountError::from_code(&error));
        }
        Ok(reply)
    }
}

impl AccountIo for ServiceIo<'_, '_> {
    fn purge_profile(&self, server: Uuid, account: Uuid) -> Result<()> {
        self.call(
            "projectAccount",
            json!({"server":server,"account":account,"action":"purge"}),
        )?;
        Ok(())
    }
    fn read(&self) -> Result<VaultRead> {
        let reply = self.call("readAccount", json!({}))?;
        Ok(VaultRead {
            value: reply.value,
            device_name: reply.device_name.ok_or(AccountError::VAULT)?,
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
        let reply = self.call(
            "requestAccount",
            json!({
                "method":method, "url":url.as_str(), "bearer":bearer,
                "body":body.map(Value::to_string)
            }),
        )?;
        Ok(HttpReply {
            status: reply.status.ok_or(AccountError::UNEXPECTED)?,
            body: reply.body.ok_or(AccountError::UNEXPECTED)?,
        })
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Profile,
    Validate,
    Journal {
        profile: PlaybackProfile,
        event: Value,
    },
    Queue {
        profile: PlaybackProfile,
        source: QueueSource,
    },
    StorageGrant {
        profile: PlaybackProfile,
        recording_id: Uuid,
    },
}

#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
enum QueueSource {
    Single { recording_id: Uuid },
    Catalog,
    Liked,
    Playlist { playlist_id: Uuid },
}

fn dispatch(io: &ServiceIo<'_, '_>, raw: &str) -> Result<Value> {
    let request: Request =
        serde_json::from_str(raw).map_err(|_| AccountError("VALIDATION_FAILED"))?;
    let _transaction = ACCOUNT_GATE.lock().map_err(|_| AccountError::VAULT)?;
    let core = AccountCore(io);
    match request {
        Request::Profile => serde_json::to_value(core.playback_profile()?),
        Request::Validate => { core.status()?; serde_json::to_value(core.playback_profile()?) }
        Request::Journal { profile, event } => {
            if core.playback_profile()? != profile {
                return Err(AccountError("AUTH_FORBIDDEN"));
            }
            let scope = serde_json::to_value(profile).map_err(|_| AccountError::UNEXPECTED)?;
            io.call("projectAccount", json!({"action":"playback_journal","server":scope["server"],"account":scope["account"],"event":event}))?;
            return Ok(json!({}));
        }
        Request::Queue { profile, source } => {
            if core.playback_profile()? != profile {
                return Err(AccountError("AUTH_FORBIDDEN"));
            }
            let mut args = serde_json::to_value(source).map_err(|_| AccountError::UNEXPECTED)?;
            args["action"] = json!("playback_queue");
            let scope = serde_json::to_value(profile).map_err(|_| AccountError::UNEXPECTED)?;
            args["server"] = scope["server"].clone();
            args["account"] = scope["account"].clone();
            return Ok(Value::Object(io.call("projectAccount", args)?.other));
        }
        Request::StorageGrant {
            profile,
            recording_id,
        } => serde_json::to_value(core.storage_grant(profile, recording_id)?),
    }
    .map_err(|_| AccountError::UNEXPECTED)
}

#[no_mangle]
pub extern "system" fn Java_app_meowwave_client_PlaybackAccountBridge_nativeRequest<'local>(
    mut env: JNIEnv<'local>,
    bridge: JObject<'local>,
    input: JString<'local>,
) -> jstring {
    let result = (|| {
        let raw: String = env
            .get_string(&input)
            .map_err(|_| AccountError::UNEXPECTED)?
            .into();
        if raw.len() > 64 * 1024 {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        let io = ServiceIo {
            env: RefCell::new(&mut env),
            bridge: &bridge,
        };
        dispatch(&io, &raw)
    })();
    let data = Zeroizing::new(match result {
        Ok(value) => json!({"value":value}).to_string(),
        Err(error) => json!({"error":error}).to_string(),
    });
    let _ = env.exception_clear();
    env.new_string(data.as_str())
        .map(JString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

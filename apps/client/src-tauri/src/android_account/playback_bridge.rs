//! JNI service entry point, available without a Tauri Activity. Reuses the
//! account core and serializes credential refresh with the existing worker.
use std::cell::{Cell, RefCell};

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
    downloads::{sources::AudioSource, DownloadControl, DownloadWork},
    playback::PlaybackProfile,
    sync::SyncIo,
    AccountCore, AccountError, AccountIo, HttpReply, Result, VaultRead,
};

struct ServiceIo<'local, 'env> {
    env: RefCell<&'env mut JNIEnv<'local>>,
    bridge: &'env JObject<'local>,
    retry_after: Cell<u64>,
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
        if let Some(seconds) = reply.retry_after {
            self.retry_after
                .set(self.retry_after.get().max(seconds.clamp(1, 3600)));
        }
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
        let mut reply = self.call("readAccount", json!({}))?;
        Ok(VaultRead {
            value: reply.take_text()?,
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

impl SyncIo for ServiceIo<'_, '_> {
    fn sync_request(
        &self,
        method: &str,
        url: &Url,
        token: &str,
        idempotency: Option<Uuid>,
        body: Option<&Value>,
        limit: usize,
    ) -> Result<HttpReply> {
        let reply = self.call(
            "requestAccount",
            json!({
                "method":method,"url":url.as_str(),"bearer":token,"idempotency_key":idempotency,
                "body":body.map(Value::to_string),"limit":limit
            }),
        )?;
        Ok(HttpReply {
            status: reply.status.ok_or(AccountError::UNEXPECTED)?,
            body: reply.body.ok_or(AccountError::UNEXPECTED)?,
        })
    }
    fn project(&self, server: Uuid, account: Uuid, action: &str, mut args: Value) -> Result<Value> {
        args["server"] = json!(server);
        args["account"] = json!(account);
        args["action"] = json!(action);
        Ok(self.call("projectAccount", args)?.into_projection())
    }
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Request {
    Profile,
    Validate,
    DownloadControl {
        command: DownloadControl,
    },
    DownloadWork {
        profile: PlaybackProfile,
        command: DownloadWork,
    },
    BackgroundSync {
        profile: PlaybackProfile,
    },
    Journal {
        profile: PlaybackProfile,
        event: Value,
    },
    Queue {
        profile: PlaybackProfile,
        source: QueueSource,
    },
    ArtworkGrant {
        profile: PlaybackProfile,
        release_id: Uuid,
    },
    BackgroundGrant {
        profile: PlaybackProfile,
        kind: crate::android_account_core::sync::ArtworkKind,
        id: Uuid,
    },
    BackgroundLookup {
        profile: PlaybackProfile,
        digest: String,
        size: u64,
    },
    LyricsGrant {
        profile: PlaybackProfile,
        recording_id: Uuid,
    },
    PlaybackGrant {
        profile: PlaybackProfile,
        recording_id: Uuid,
    },
    AcquireSources {
        profile: PlaybackProfile,
        recording_id: Uuid,
        attempt: Uuid,
        metered: bool,
    },
    AcquisitionStatus {
        profile: PlaybackProfile,
        operation_id: Uuid,
    },
    StorageGrant {
        profile: PlaybackProfile,
        recording_id: Uuid,
    },
}

#[derive(Deserialize, serde::Serialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
enum QueueSource {
    Single {
        recording_id: Uuid,
    },
    Catalog,
    Liked,
    Downloaded,
    Playlist {
        playlist_id: Uuid,
    },
    Release {
        release_id: Uuid,
    },
    Artist {
        artist_id: Uuid,
    },
    Personal {
        recording_ids: Vec<Uuid>,
        collection_id: Uuid,
        context_kind: crate::android_account_core::playback::PersonalQueueKind,
    },
}

fn dispatch(io: &ServiceIo<'_, '_>, raw: &str) -> Result<Value> {
    let request: Request =
        serde_json::from_str(raw).map_err(|_| AccountError("VALIDATION_FAILED"))?;
    let _transaction = ACCOUNT_GATE.lock().map_err(|_| AccountError::VAULT)?;
    let core = AccountCore(io);
    match request {
        Request::Profile => serde_json::to_value(core.playback_profile()?),
        Request::DownloadControl { command } => {
            command.validate()?;
            let (profile, device) = core.download_identity()?;
            if matches!(&command, DownloadControl::SourcePolicy) {
                return serde_json::to_value(core.download_source_policy(profile)?).map_err(|_| AccountError::UNEXPECTED);
            }
            let scope = serde_json::to_value(profile).map_err(|_| AccountError::UNEXPECTED)?;
            let result = io.call("projectAccount", json!({"action":"downloads_control","server":scope["server"],"account":scope["account"],"device":device,"command":command}))?;
            return Ok(Value::Object(result.other));
        }
        Request::DownloadWork { profile, command } => {
            let (active, device) = core.download_identity()?;
            if profile != active { return Err(AccountError("AUTH_FORBIDDEN")); }
            let scope = serde_json::to_value(profile).map_err(|_| AccountError::UNEXPECTED)?;
            let result = io.call("projectAccount", json!({"action":"downloads_work","server":scope["server"],"account":scope["account"],"device":device,"command":command}))?;
            return Ok(Value::Object(result.other));
        }
        Request::BackgroundSync { profile } => {
            if core.playback_profile()? != profile { return Err(AccountError("AUTH_FORBIDDEN")); }
            serde_json::to_value(core.sync_step()?)
        }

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
            if let QueueSource::Personal { recording_ids, collection_id, .. } = &source {
                if recording_ids.is_empty() || recording_ids.len()>1000 || collection_id.is_nil() || recording_ids.iter().any(Uuid::is_nil) { return Err(AccountError("VALIDATION_FAILED")); }
            }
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
        Request::ArtworkGrant { profile,release_id } => serde_json::to_value(core.artwork_grant(profile,release_id)?),
        Request::BackgroundGrant {profile,kind,id}=>serde_json::to_value(core.background_for(profile,kind,id)?),
        Request::BackgroundLookup {profile,digest,size}=>serde_json::to_value(core.background_lookup(profile,digest,size)?),
        Request::LyricsGrant {profile,recording_id}=>serde_json::to_value(core.lyrics_grant(profile,recording_id)?),
        Request::PlaybackGrant {profile,recording_id}=>serde_json::to_value(core.playback_grant(profile,recording_id)?),
        Request::AcquireSources { profile, recording_id, attempt, metered } => {
            // Validate current native queue under ACCOUNT_GATE before any POST.
            // A canceled/paused job or changed Wi-Fi policy cannot create a new request.
            let (active, device) = core.download_identity()?;
            if profile != active { return Err(AccountError("AUTH_FORBIDDEN")); }
            let scope = serde_json::to_value(profile).map_err(|_| AccountError::UNEXPECTED)?;
            let command = DownloadWork::AcquisitionCheck {recording_id,attempt,metered};
            let result = io.call("projectAccount", json!({"action":"downloads_work","server":scope["server"],"account":scope["account"],"device":device,"command":command}))?;
            let result=Value::Object(result.other);
            if result["stale"] == true { return Err(AccountError("DOWNLOAD_STALE")); }
            if result["waiting_wifi"] == true { return Err(AccountError("DOWNLOAD_WAITING_WIFI")); }
            #[derive(Deserialize)]
            struct Captured {
                recording_id: Uuid,
                operation_id: Uuid,
                source_preferences: Option<Vec<AudioSource>>,
            }
            let captured: Captured=serde_json::from_value(result["request"].clone()).map_err(|_|AccountError::UNEXPECTED)?;
            serde_json::to_value(core.request_download_sources(profile,captured.recording_id,captured.operation_id,captured.source_preferences)?)
        },
        Request::AcquisitionStatus { profile, operation_id } =>
            serde_json::to_value(core.download_source_status(profile, operation_id)?),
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
    let result: Result<(Result<Value>, u64)> = (|| {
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
            retry_after: Cell::new(0),
        };
        let outcome = dispatch(&io, &raw);
        Ok((outcome, io.retry_after.get()))
    })();
    let data = Zeroizing::new(match result {
        Ok((Ok(value), retry)) => json!({"value":value,"retry_after":retry}).to_string(),
        Ok((Err(error), retry)) => json!({"error":error,"retry_after":retry}).to_string(),
        Err(error) => json!({"error":error}).to_string(),
    });
    let _ = env.exception_clear();
    env.new_string(data.as_str())
        .map(JString::into_raw)
        .unwrap_or(std::ptr::null_mut())
}

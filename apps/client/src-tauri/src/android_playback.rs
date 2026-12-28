//! Typed Android-only IPC into MediaController. No URLs, external source
//! selection, arbitrary session commands, file paths or account credentials.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::{plugin::PluginHandle, Manager, State, Wry};
use uuid::Uuid;

pub(super) struct AndroidPlayback(PluginHandle<Wry>);

pub(super) fn plugin() -> tauri::plugin::TauriPlugin<Wry> {
    tauri::plugin::Builder::new("android-playback")
        .setup(|app, api| {
            let handle =
                api.register_android_plugin("app.meowwave.client", "AndroidPlaybackPlugin")?;
            app.manage(AndroidPlayback(handle));
            Ok(())
        })
        .build()
}

type Result<T> = std::result::Result<T, String>;

impl AndroidPlayback {
    async fn request(&self, args: Value) -> Result<Value> {
        let handle = self.0.clone();
        let reply: Value = tauri::async_runtime::spawn_blocking(move || {
            handle.run_mobile_plugin("playbackRequest", args)
        })
        .await
        .map_err(|_| "AUDIO_PLAYER_UNAVAILABLE".to_owned())?
        .map_err(|_| "AUDIO_PLAYER_UNAVAILABLE".to_owned())?;
        if let Some(code) = reply.get("error").and_then(Value::as_str) {
            // Snapshot includes an optional playback error (while controls
            // remain available). Transport failures have no queue_id.
            if reply.get("queue_id").is_none() {
                return Err(code.to_owned());
            }
        }
        Ok(reply)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "source", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum QueueSource {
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
        #[serde(skip_serializing_if = "Option::is_none")]
        recording_ids: Option<Vec<Uuid>>,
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

#[derive(Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum Control {
    Play,
    Pause,
    Next,
    Previous,
    Seek { position_ms: u64 },
    Shuffle { enabled: bool },
    Repeat { mode: u8 },
    Select { entry_id: Uuid },
    PlayNext { recording_id: Uuid },
    Append { recording_id: Uuid },
}

#[tauri::command]
pub(super) async fn android_playback_snapshot(
    state: State<'_, AndroidPlayback>,
    offset: u32,
    limit: u32,
) -> Result<Value> {
    if offset > 25_000 || !(1..=100).contains(&limit) {
        return Err("VALIDATION_FAILED".into());
    }
    state
        .request(json!({"kind":"snapshot","offset":offset,"limit":limit}))
        .await
}

#[tauri::command]
pub(super) async fn android_playback_queue(
    state: State<'_, AndroidPlayback>,
    source: QueueSource,
    shuffle: bool,
    start_recording_id: Option<Uuid>,
) -> Result<Value> {
    if let QueueSource::Release {
        recording_ids: Some(ids),
        release_id,
    } = &source
    {
        if ids.is_empty() || ids.len() > 1000 || release_id.is_nil() || ids.iter().any(Uuid::is_nil)
        {
            return Err("VALIDATION_FAILED".into());
        }
    }
    if let QueueSource::Personal {
        recording_ids,
        collection_id,
        ..
    } = &source
    {
        if recording_ids.is_empty()
            || recording_ids.len() > 1000
            || collection_id.is_nil()
            || recording_ids.iter().any(Uuid::is_nil)
        {
            return Err("VALIDATION_FAILED".into());
        }
    }
    state.request(json!({"kind":"queue","source":source,"shuffle":shuffle,"start_recording_id":start_recording_id})).await
}

#[tauri::command]
pub(super) async fn android_playback_control(
    state: State<'_, AndroidPlayback>,
    control: Control,
) -> Result<Value> {
    let mut args = serde_json::to_value(control).map_err(|_| "VALIDATION_FAILED".to_owned())?;
    args["kind"] = json!("control");
    state.request(args).await
}

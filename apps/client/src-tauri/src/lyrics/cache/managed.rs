//! Permanent private sidecars. The JSON manifest retains identity and rights;
//! the adjacent LRC/TXT preserves the original provider text for portability.
use std::path::PathBuf;

use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::Entry;
use crate::{
    library::local_audio::lyrics as files,
    lyrics::{LyricsFormat, LyricsQuery},
};

#[derive(Deserialize, Serialize)]
struct Manifest {
    recording_id: Uuid,
    provider: String,
    entry: Entry,
}

fn original_text(entry: &Entry) -> Option<(&'static str, String)> {
    let value: serde_json::Value = serde_json::from_str(&entry.original).ok()?;
    let (extension, key) = match entry.text.format {
        LyricsFormat::Lrc => ("lrc", "syncedLyrics"),
        LyricsFormat::Plain => ("txt", "plainLyrics"),
    };
    let text = value[key].as_str()?;
    (!text.trim().is_empty()).then(|| (extension, text.to_owned()))
}

pub(super) async fn save(audio: PathBuf, recording: Uuid, provider: &str, entry: &Entry) {
    // Serialization before spawning also bounds ownership to this profile.
    let Ok(bytes) = serde_json::to_vec(&serde_json::json!({
        "recording_id": recording, "provider": provider, "entry": entry,
    })) else {
        return;
    };
    let text = original_text(entry);
    let provider = provider.to_owned();
    let _ = tauri::async_runtime::spawn_blocking(move || {
        let path = files::path(&audio, recording, "lyrics.json");
        let previous = files::read(&path);
        let old = previous
            .as_deref()
            .and_then(|bytes| serde_json::from_slice::<Manifest>(bytes).ok())
            .filter(|manifest| manifest.recording_id == recording && manifest.provider == provider);
        if previous.is_some() && old.is_none() {
            return;
        }
        if !files::write(&path, &bytes, previous.as_deref()) {
            return;
        }
        if let Some((extension, text)) = text {
            let old_text = old
                .as_ref()
                .and_then(|manifest| original_text(&manifest.entry))
                .filter(|(old_extension, _)| *old_extension == extension);
            let path = files::path(&audio, recording, extension);
            let _ = files::write(
                &path,
                text.as_bytes(),
                old_text.as_ref().map(|(_, text)| text.as_bytes()),
            );
        }
    })
    .await;
}

pub(super) async fn restore(
    audio: PathBuf,
    recording: Uuid,
    provider: &str,
    query: Option<&LyricsQuery>,
) -> Option<Entry> {
    let provider = provider.to_owned();
    let query = query.cloned();
    tauri::async_runtime::spawn_blocking(move || {
        let bytes = files::read(&files::path(&audio, recording, "lyrics.json"))?;
        let mut manifest: Manifest = serde_json::from_slice(&bytes).ok()?;
        manifest.entry.retain_metadata(recording, &provider);
        (manifest.recording_id == recording
            && manifest.provider == provider
            && manifest.entry.valid(query.as_ref()))
        .then_some(manifest.entry)
    })
    .await
    .ok()
    .flatten()
}

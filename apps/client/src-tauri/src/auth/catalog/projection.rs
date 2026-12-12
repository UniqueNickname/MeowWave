//! Local presentation fallback for every catalog consumer, not just downloads.
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{display_metadata, AuthError, CatalogEntry};

pub(super) async fn attach(
    db: &mut SqliteConnection,
    device: Uuid,
    items: &mut [CatalogEntry],
) -> Result<(), sqlx::Error> {
    for entry in items {
        let CatalogEntry::Recording { recording, .. } = entry else {
            continue;
        };
        let Some(hint) = display_metadata::read(db, device, &recording.id.to_string()).await? else {
            continue;
        };
        let metadata = recording.metadata.get_or_insert_with(|| json!({
            "revision": 0, "status": "incomplete"
        }));
        let Some(fields) = metadata.as_object_mut() else {
            continue;
        };
        // Do not fill an unrelated canonical release with a local album's art.
        let same_album = fields.get("album_title").and_then(Value::as_str)
            .is_none_or(|title| hint.album.as_deref() == Some(title));
        let mut fill = |key: &str, value: Option<String>| {
            if let Some(value) = value {
                if fields.get(key).is_none_or(Value::is_null) {
                    fields.insert(key.into(), json!(value));
                }
            }
        };
        if recording.artists.is_empty() {
            fill("artist_label", Some(hint.artist));
            fill("discovery_artist_id", hint.artist_id);
        }
        fill("discovery_id", hint.discovery_id);
        if same_album {
            fill("album_title", hint.album);
            fill("discovery_album_id", hint.album_id);
            fill("artwork_url", hint.artwork_url);
        }
    }
    Ok(())
}

pub(super) async fn observation_recording(
    db: &mut SqliteConnection,
    device: Uuid,
    id: &str,
) -> Result<Option<String>, AuthError> {
    sqlx::query_scalar(
        "SELECT json_object('id',recording_id,'title',json_extract(payload,'$.title'),
                 'artists',json('[]'),'version_kind','unknown',
                 'duration_ms',coalesce(observed_duration_ms,json_extract(payload,'$.duration_ms')))
         FROM provider_observations WHERE device_id=? AND recording_id=?
         ORDER BY operation_id LIMIT 1",
    )
    .bind(device.to_string())
    .bind(id)
    .fetch_optional(db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)
}

//! Local presentation fallback for every catalog consumer, not just downloads.
use std::collections::HashMap;

use serde_json::{json, Value};
use sqlx::SqliteConnection;
use tauri::State;
use uuid::Uuid;

use super::{attach_local_info, display_metadata, AuthClient, AuthError, CatalogEntry, Recording};

pub(super) async fn attach(
    db: &mut SqliteConnection,
    device: Uuid,
    items: &mut [CatalogEntry],
) -> Result<(), sqlx::Error> {
    let ids: Vec<_> = items
        .iter()
        .filter_map(|entry| match entry {
            CatalogEntry::Recording { recording, .. } => Some(recording.id),
            _ => None,
        })
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let hints = if ids.len() == 1 {
        let id = ids[0].to_string();
        display_metadata::read(db, device, &id)
            .await?
            .map(|hint| (id, hint))
            .into_iter()
            .collect()
    } else {
        read_hints(db, device, &ids).await?
    };
    for entry in items {
        let CatalogEntry::Recording { recording, .. } = entry else {
            continue;
        };
        let Some(hint) = hints.get(&recording.id.to_string()).cloned() else {
            continue;
        };
        fill_metadata(recording, hint);
    }
    Ok(())
}

pub(crate) async fn read_hints(
    db: &mut SqliteConnection,
    device: Uuid,
    ids: &[Uuid],
) -> Result<HashMap<String, display_metadata::DisplayMetadata>, sqlx::Error> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "WITH RECURSIVE linked(requested,id) AS (
           SELECT value,value FROM json_each(?1)
           UNION SELECT l.requested,r.entity_id FROM cached_entities r JOIN linked l
             ON json_extract(r.payload,'$.recording_id')=l.id WHERE r.kind='recording_redirect'
         ), ranked AS (
           SELECT l.requested, p.display_metadata,
                  row_number() OVER (PARTITION BY l.requested
                    ORDER BY json_extract(p.display_metadata,'$.album') IS NULL,p.operation_id) AS priority
           FROM linked l JOIN provider_observations p ON p.recording_id=l.id
           WHERE p.device_id=?2 AND p.display_metadata IS NOT NULL
         ) SELECT requested,display_metadata FROM ranked WHERE priority=1",
    )
    .bind(json!(ids).to_string())
    .bind(device.to_string())
    .fetch_all(&mut *db)
    .await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, payload)| {
            let hint = serde_json::from_str::<display_metadata::DisplayMetadata>(&payload)
                .ok()?
                .validated()?;
            Some((id, hint))
        })
        .collect())
}

fn fill_metadata(recording: &mut Recording, hint: display_metadata::DisplayMetadata) {
    let metadata = recording
        .metadata
        .get_or_insert_with(|| json!({"revision": 0, "status": "incomplete"}));
    let Some(fields) = metadata.as_object_mut() else {
        return;
    };
    // Do not fill an unrelated canonical release with a local album's art.
    let same_album = fields
        .get("album_title")
        .and_then(Value::as_str)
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

pub(super) async fn observation_recording(
    db: &mut SqliteConnection,
    device: Uuid,
    id: &str,
) -> Result<Option<String>, AuthError> {
    sqlx::query_scalar(
        "SELECT coalesce(
            (SELECT catalog_payload FROM managed_audio WHERE recording_id=?2),
            (SELECT json_object('id',recording_id,'title',json_extract(payload,'$.title'),
                'artists',json('[]'),'version_kind','unknown',
                'duration_ms',coalesce(observed_duration_ms,json_extract(payload,'$.duration_ms')))
             FROM provider_observations WHERE device_id=?1 AND recording_id=?2
             ORDER BY operation_id LIMIT 1))",
    )
    .bind(device.to_string())
    .bind(id)
    .fetch_one(db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)
}

/// Read a bounded set of current local projections using one IPC request.
/// The response is keyed by the requested ID, including catalog redirects.
#[tauri::command]
pub(crate) async fn catalog_metadata(
    state: State<'_, AuthClient>,
    recording_ids: Vec<Uuid>,
) -> Result<HashMap<String, Recording>, AuthError> {
    if recording_ids.is_empty() || recording_ids.len() > 250 {
        return Err(AuthError::ValidationFailed);
    }
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = super::super::profile_db::open_offline_database(&state, session).await?;
    read_batch(&mut db, session.device, &recording_ids).await
}

pub(super) async fn read_batch(
    db: &mut SqliteConnection,
    device: Uuid,
    ids: &[Uuid],
) -> Result<HashMap<String, Recording>, AuthError> {
    read_batch_with_state(db, device, ids, true).await
}

async fn read_batch_with_state(
    db: &mut SqliteConnection,
    device: Uuid,
    ids: &[Uuid],
    include_state: bool,
) -> Result<HashMap<String, Recording>, AuthError> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "WITH RECURSIVE linked(requested,id) AS (
           SELECT value,value FROM json_each(?)
           UNION SELECT l.requested,json_extract(r.payload,'$.recording_id')
             FROM linked l JOIN cached_entities r ON r.kind='recording_redirect' AND r.entity_id=l.id
         )
         SELECT l.requested,c.payload FROM linked l JOIN cached_entities c
           ON c.kind='recording' AND c.entity_id=l.id
         WHERE NOT EXISTS(SELECT 1 FROM cached_entities r
             WHERE r.kind='recording_redirect' AND r.entity_id=l.id)",
    )
    .bind(json!(ids).to_string())
    .fetch_all(&mut *db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let mut result = HashMap::new();
    for (requested, payload) in rows {
        match serde_json::from_str::<Recording>(&payload) {
            Ok(recording) => {
                result.insert(requested, CatalogEntry::from(recording));
            }
            // The download list can still display an old/corrupt catalog
            // entry using its managed payload, observation or on-disk title.
            Err(_) if !include_state => {}
            Err(_) => return Err(AuthError::SyncStorageUnavailable),
        }
    }
    let missing: Vec<_> = ids
        .iter()
        .map(Uuid::to_string)
        .filter(|id| !result.contains_key(id))
        .collect();
    if !missing.is_empty() {
        let fallback: Vec<(String, String)> = sqlx::query_as(
            "WITH requested(id) AS (SELECT value FROM json_each(?2)),
             candidates AS (
               SELECT r.id, coalesce(
                 (SELECT catalog_payload FROM managed_audio WHERE recording_id=r.id),
                 (SELECT json_object('id',recording_id,'title',json_extract(payload,'$.title'),
                     'artists',json('[]'),'version_kind','unknown',
                     'duration_ms',coalesce(observed_duration_ms,json_extract(payload,'$.duration_ms')))
                  FROM provider_observations WHERE device_id=?1 AND recording_id=r.id
                  ORDER BY operation_id LIMIT 1)) AS payload
               FROM requested r
             ) SELECT id,payload FROM candidates WHERE payload IS NOT NULL",
        )
        .bind(device.to_string())
        .bind(json!(missing).to_string())
        .fetch_all(&mut *db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        for (id, payload) in fallback {
            match serde_json::from_str::<Recording>(&payload) {
                Ok(recording) => {
                    result.insert(id, CatalogEntry::from(recording));
                }
                Err(_) if !include_state => {}
                Err(_) => return Err(AuthError::SyncStorageUnavailable),
            }
        }
    }
    let (keys, mut entries): (Vec<_>, Vec<_>) = result.into_iter().unzip();
    if include_state {
        attach_local_info(db, device, &mut entries).await
    } else {
        attach(db, device, &mut entries).await
    }
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(keys
        .into_iter()
        .zip(entries)
        .filter_map(|(id, entry)| match entry {
            CatalogEntry::Recording { recording, .. } => Some((id, recording)),
            _ => None,
        })
        .collect())
}

/// Bounded presentation read without personal state or extra per-track IPC.
#[cfg(windows)]
pub(crate) async fn read_display_batch(
    db: &mut SqliteConnection,
    device: Uuid,
    ids: &[Uuid],
) -> Result<HashMap<String, Value>, AuthError> {
    read_batch_with_state(db, device, ids, false)
        .await
        .map(|records| {
            records
                .into_iter()
                .filter_map(|(id, record)| Some((id, serde_json::to_value(record).ok()?)))
                .collect()
        })
}

/// Return the same hydrated presentation to native downloads and artwork.
pub(crate) async fn read_display(
    db: &mut SqliteConnection,
    device: Uuid,
    id: &str,
) -> Option<Value> {
    let id = Uuid::parse_str(id).ok()?;
    let mut records = read_batch_with_state(db, device, &[id], false).await.ok()?;
    serde_json::to_value(records.remove(&id.to_string())?).ok()
}

#[cfg(test)]
mod tests;

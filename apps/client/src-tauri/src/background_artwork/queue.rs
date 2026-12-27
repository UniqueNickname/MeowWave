use super::{matching_session, AuthClient, AuthError};
use crate::library::{
    local_profile::{hold_profile_scope, profile_scope},
    profile_db::open_database,
};
use serde_json::{json, Value};
use tauri::State;

#[tauri::command]
pub(crate) async fn ambient_background_queue(
    state: State<'_, AuthClient>,
) -> Result<Value, AuthError> {
    let scope = profile_scope(&state).await?;
    let mut remote: Result<Value, AuthError> = {
        let mut current = state.lock_session().await;
        let session = matching_session(&mut current, &state, &scope)?;
        session
            .request_json(
                &state,
                "v1/storage/background-artwork/queue",
                65_536,
                |url| state.http.get(url),
            )
            .await
    };
    // Incrementally recover existing digest-only jobs from profile-local artwork.
    let recovering = if remote
        .as_ref()
        .ok()
        .and_then(|v| v["items"].as_array())
        .is_some_and(|items| !items.is_empty())
    {
        super::metadata::scan(&state, &scope).await.unwrap_or(false)
    } else {
        false
    };
    let mut db = open_database(&scope.path).await?;
    if let Ok(queue) = &mut remote {
        if let Some(items) = queue["items"].as_array_mut() {
            let mut generated = 0;
            for item in items {
                let Some(key) = item["source_digest"].as_str().map(str::to_owned) else {
                    continue;
                };
                if let Ok((labels, count, mut preview)) =
                    super::metadata::labels(&mut db, &key).await
                {
                    if preview.is_none() && generated < 12 {
                        let path = scope.path.clone();
                        let lookup = key.clone();
                        if let Some(bytes) = tauri::async_runtime::spawn_blocking(move || {
                            super::cache::preview(&path, &lookup)
                        })
                        .await
                        .ok()
                        .flatten()
                        {
                            generated += 1;
                            preview = Some(super::data_url(&bytes));
                            let _lease = hold_profile_scope(&state, &scope).await?;
                            let _ = super::metadata::insert_preview(&mut db, &key, bytes).await;
                        }
                    }
                    item["labels"] = json!(labels);
                    item["label_count"] = json!(count);
                    item["preview"] = json!(preview);
                }
            }
        }
    }
    let _lease = hold_profile_scope(&state, &scope).await?;
    // Local requests belong to this profile only. Server counts are kept
    // separate because a local intent can already be in the shared queue.
    #[derive(sqlx::FromRow, serde::Serialize)]
    struct LocalItem {
        recording_id: String,
        title: String,
        album: Option<String>,
        artist: Option<String>,
        #[serde(skip_serializing)]
        total: i64,
    }
    let local_items: Vec<LocalItem> = sqlx::query_as(
        "SELECT i.recording_id,a.title,
         coalesce(json_extract(a.catalog_payload,'$.metadata.album_title'),json_extract(c.payload,'$.metadata.album_title')) AS album,
         coalesce(json_extract(a.catalog_payload,'$.metadata.artist_label'),json_extract(c.payload,'$.metadata.artist_label'),json_extract(a.catalog_payload,'$.artists[0].name'),json_extract(c.payload,'$.artists[0].name')) AS artist,
         COUNT(*) OVER() AS total FROM background_artwork_download_intents i
         JOIN managed_audio a ON a.recording_id=i.recording_id AND a.asset_id=i.asset_id
         LEFT JOIN cached_entities c ON c.kind='recording' AND c.entity_id=i.recording_id
         ORDER BY i.next_attempt,i.recording_id LIMIT 100",
    ).fetch_all(&mut db).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
    let local_total = local_items.first().map(|row| row.total).unwrap_or_default();
    Ok(
        json!({"server":remote.ok(),"local_total":local_total,"local_items":local_items,"recovering":recovering}),
    )
}

/// Visible ready rows can fetch a verified, already-existing shared variant.
/// Lookup-only requests never schedule upscaling or upload a source image.
#[tauri::command]
pub(crate) async fn ambient_background_queue_preview(
    state: State<'_, AuthClient>,
    source_digest: String,
) -> Result<Option<String>, AuthError> {
    if !meowwave_native_music::artwork_upload::valid_bytes(&source_digest, 1) {
        return Err(AuthError::ValidationFailed);
    }
    let scope = profile_scope(&state).await?;
    let mut db = open_database(&scope.path).await?;
    if let (_, _, Some(preview)) = super::metadata::labels(&mut db, &source_digest)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?
    {
        hold_profile_scope(&state, &scope).await?;
        return Ok(Some(preview));
    }
    drop(db);
    let result: super::Demand = {
        let mut current = state.lock_session().await;
        let session = matching_session(&mut current, &state, &scope)?;
        session
            .request_json(
                &state,
                "v1/storage/background-artwork/request",
                8192,
                |url| {
                    state.http.post(url).json(
                        &json!({"source_digest":source_digest,"size_bytes":1,"lookup_only":true}),
                    )
                },
            )
            .await?
    };
    let Some(grant) = result.grant else {
        return Ok(None);
    };
    let image = crate::library::catalog::artwork::shared::transfer(grant).await;
    let preview = tauri::async_runtime::spawn_blocking(move || {
        super::metadata::thumbnail(&super::decode(image.as_deref()?)?)
    })
    .await
    .ok()
    .flatten();
    let Some(bytes) = preview else {
        return Ok(None);
    };
    let output = super::data_url(&bytes);
    let mut db = open_database(&scope.path).await?;
    let _lease = hold_profile_scope(&state, &scope).await?;
    super::metadata::insert_preview(&mut db, &source_digest, bytes)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(Some(output))
}

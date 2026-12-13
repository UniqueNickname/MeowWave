use std::{collections::HashSet, net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use uuid::Uuid;

use crate::{
    auth::{idempotency_key, local_peer, require_active, AuthFailure},
    playlists::{apply_create, apply_item, get_playlist, ItemOperation, PlaylistInput},
    recommendations::{responses::response, Recommendations},
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SaveInput {
    title: String,
}

pub(crate) async fn save_collection(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<SaveInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(collection) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let request = idempotency_key(&headers).ok_or(AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *tx, &headers).await?;
    let collection_id = collection.to_string();
    // Bind the receipt to the snapshot, account and device. An identical
    // retry after a lost response must not create another playlist.
    let identity = format!(
        "recommendation-playlist/{}/{}/{collection}/{request}",
        account.user_id, account.device_id
    );
    let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, identity.as_bytes());
    let playlist_id = id.to_string();
    let request_id = format!("recommendation:{request}");
    let create = PlaylistInput {
        id,
        title: input.title,
        description: None,
    };
    create.validate()?;
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT playlist_id FROM playlist_receipts
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .fetch_optional(&mut *tx)
    .await?;
    if existing.is_some() {
        // apply_create validates the digest even on replay.
        apply_create(&mut tx, &account, &request_id, create).await?;
        let playlist = get_playlist(&mut tx, &account.user_id, &playlist_id)
            .await?
            .ok_or(AuthFailure::PlaylistNotFound)?;
        tx.commit().await?;
        return Ok(response(StatusCode::CREATED, playlist));
    }
    let kind: String =
        sqlx::query_scalar("SELECT kind FROM recommendation_runs WHERE id = ? AND user_id = ?")
            .bind(&collection_id)
            .bind(&account.user_id)
            .fetch_optional(&mut *tx)
            .await?
            .ok_or(AuthFailure::RecommendationNotFound)?;
    if kind != "daily_mix" && kind != "thematic" {
        return Err(AuthFailure::Validation);
    }
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT i.recording_id FROM recommendation_run_items i
         WHERE i.run_id = ? AND NOT EXISTS (
             SELECT 1 FROM recommendation_disliked_recordings d
             WHERE d.user_id = ? AND d.recording_id = i.recording_id
         ) ORDER BY i.position LIMIT 251",
    )
    .bind(&collection_id)
    .bind(&account.user_id)
    .fetch_all(&mut *tx)
    .await?;
    if ids.is_empty() || ids.len() > 250 {
        return Err(AuthFailure::Validation);
    }
    let mut seen = HashSet::new();
    let mut tracks = Vec::new();
    for recording in ids {
        let track = crate::catalog::resolve_track(&mut tx, &recording)
            .await?
            .ok_or(AuthFailure::TrackNotFound)?;
        if seen.insert(track.id) {
            tracks.push(track.id);
        }
    }
    let (mut playlist, _) = apply_create(&mut tx, &account, &request_id, create).await?;
    let mut after = None;
    for recording in tracks {
        let item = Uuid::new_v5(&id, recording.as_bytes());
        let operation = ItemOperation::synced_insertion(playlist.revision, item, recording, after);
        let item_request = format!("recommendation:{item}");
        (playlist, _) =
            apply_item(&mut tx, &account, &playlist_id, &item_request, operation).await?;
        after = Some(item);
    }
    tx.commit().await?;
    Ok(response(StatusCode::CREATED, playlist))
}

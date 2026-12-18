use super::Candidate;
use crate::auth::{iso_time, AuthFailure};
use crate::recommendations::pipeline::ScoringSource;
use axum::extract::Json;
use axum::http::header;
use axum::http::StatusCode;
use axum::response::IntoResponse;
use axum::response::Response;
use serde::Serialize;
use serde_json::json;
use serde_json::Value;
use sqlx::SqliteConnection;

pub(crate) fn page(
    status: StatusCode,
    items: Vec<Value>,
    next: Option<String>,
    has_more: bool,
) -> Response {
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(next) = next {
        body["next_cursor"] = json!(next);
    }
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

pub(crate) fn response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

pub(crate) fn item_json(
    position: i64,
    recording_id: String,
    release_id: Option<String>,
    scoring_source: &ScoringSource,
) -> Value {
    let mut item = json!({
        "position": position,
        "recording_id": recording_id,
        "provider_source_ids": [],
        "scoring_source": scoring_source,
    });
    if let Some(release_id) = release_id {
        item["release_id"] = json!(release_id);
    }
    item
}

pub(crate) async fn batch_json(
    database: &mut SqliteConnection,
    stream_id: &str,
    revision: i64,
    state: &str,
    expires_at: i64,
    items: &[Candidate],
) -> Result<Value, AuthFailure> {
    let mut entries = Vec::with_capacity(items.len());
    for (position, candidate) in items.iter().enumerate() {
        entries.push(item_json(
            i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?,
            candidate.id.clone(),
            candidate.release_id.clone(),
            &candidate.scoring_source,
        ));
    }
    hydrate_items(database, &mut entries).await?;
    stream_json(stream_id, revision, state, expires_at, entries)
}

pub(crate) fn stream_json(
    stream_id: &str,
    revision: i64,
    state: &str,
    expires_at: i64,
    entries: Vec<Value>,
) -> Result<Value, AuthFailure> {
    Ok(json!({
        "id": stream_id,
        "revision": revision,
        "state": state,
        "expires_at": iso_time(expires_at)?,
        "items": entries,
    }))
}

pub(super) async fn hydrate_items(
    db: &mut SqliteConnection,
    items: &mut [Value],
) -> Result<(), AuthFailure> {
    let ids = items
        .iter()
        .filter_map(|item| item["recording_id"].as_str())
        .collect::<Vec<_>>();
    let tracks = crate::catalog::recommendation_tracks(db, &ids).await?;
    let release_ids = items
        .iter()
        .filter_map(|item| item["release_id"].as_str())
        .collect::<Vec<_>>();
    let releases = crate::catalog::recommendation_release_cards(db, &release_ids).await?;
    let mut ids = tracks
        .values()
        .map(|track| track.id.to_string())
        .collect::<Vec<_>>();
    ids.sort_unstable();
    ids.dedup();
    let ids_json = serde_json::to_string(&ids).map_err(|_| AuthFailure::Unavailable)?;
    let display = crate::catalog::recommendation_display(db, &ids_json).await?;
    let rows: Vec<(String, String)> = sqlx::query_as(
        "SELECT s.recording_id, json_group_array(s.id ORDER BY s.id)
         FROM json_each(?) j JOIN recording_sources s ON s.recording_id = j.value
         GROUP BY s.recording_id",
    )
    .bind(ids_json)
    .fetch_all(db)
    .await?;
    let sources: std::collections::HashMap<_, _> = rows.into_iter().collect();
    for item in items {
        if let Some(track) = item["recording_id"].as_str().and_then(|id| tracks.get(id)) {
            let canonical = track.id.to_string();
            item["recording_id"] = json!(canonical);
            item["recording"] = json!(track);
            if let Some(metadata) = display.get(&canonical) {
                item["display"] = json!(metadata);
            }
            if let Some(ids) = sources.get(&canonical) {
                item["provider_source_ids"] =
                    serde_json::from_str(ids).map_err(|_| AuthFailure::Unavailable)?;
            }
        }
        if let Some(release) = item["release_id"].as_str().and_then(|id| releases.get(id)) {
            item["release"] = release.clone();
        }
    }
    Ok(())
}

pub(crate) fn batch_state(selected: usize, wanted: usize) -> &'static str {
    match selected {
        0 => "exhausted",
        n if n >= wanted => "ready",
        _ => "partial",
    }
}

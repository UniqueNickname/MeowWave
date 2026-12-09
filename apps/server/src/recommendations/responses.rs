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
        "scoring_source": {
            "kind": match scoring_source {
                ScoringSource::Tags => json!("tags"),
                ScoringSource::Embedding { .. } => json!("embedding"),
            },
            "model_id": match scoring_source {
                ScoringSource::Tags => serde_json::Value::Null,
                ScoringSource::Embedding { model_id, .. } => json!(model_id),
            },
            "version": match scoring_source {
                ScoringSource::Tags => serde_json::Value::Null,
                ScoringSource::Embedding { version, .. } => json!(version),
            },
        },
    });
    if let Some(release_id) = release_id {
        item["release_id"] = json!(release_id);
    }
    item
}

pub(crate) fn batch_json(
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
    Ok(json!({
        "id": stream_id,
        "revision": revision,
        "state": state,
        "expires_at": iso_time(expires_at)?,
        "items": entries,
    }))
}

pub(crate) fn batch_state(selected: usize, wanted: usize) -> &'static str {
    match selected {
        0 => "exhausted",
        n if n >= wanted => "ready",
        _ => "partial",
    }
}

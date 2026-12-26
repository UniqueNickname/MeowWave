//! Read-only personal projection of shared media work. Never expose job IDs,
//! node/device metadata, source locations, lease details, model files or content.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::PathRejection, ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::get,
    Router,
};
use serde::Serialize;
use serde_json::json;
use sqlx::SqliteConnection;

use super::{embedding_analysis, Catalog};
use crate::{
    auth::{local_peer, now_ms, require_active, AuthFailure},
    operations::respond,
    scheduler::embedding::slot,
};

pub(super) fn routes() -> Router<Arc<Catalog>> {
    Router::new().route("/v1/me/media-work/{kind}", get(read))
}

#[derive(Clone, Copy)]
enum Kind {
    Lyrics,
    Embeddings,
}

impl TryFrom<&str> for Kind {
    type Error = AuthFailure;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "lyrics" => Ok(Self::Lyrics),
            "embeddings" => Ok(Self::Embeddings),
            _ => Err(AuthFailure::Validation),
        }
    }
}

#[derive(sqlx::FromRow, Serialize)]
struct Row {
    recording_id: String,
    title: String,
    artist: Option<String>,
    album: Option<String>,
    duration_ms: Option<i64>,
    phase: String,
    #[serde(skip)]
    total: i64,
    #[serde(skip)]
    complete: i64,
    #[serde(skip)]
    active: i64,
    #[serde(skip)]
    pending: i64,
    #[serde(skip)]
    failed: i64,
    #[serde(skip)]
    missing: i64,
    #[serde(skip)]
    not_queued: i64,
}

#[derive(Serialize, Default)]
struct Summary {
    enabled: bool,
    total: i64,
    complete: i64,
    active: i64,
    pending: i64,
    failed: i64,
    missing: i64,
    not_queued: i64,
    items: Vec<Row>,
}

impl Summary {
    fn enabled(items: Vec<Row>) -> Self {
        let mut summary = Self {
            enabled: true,
            ..Self::default()
        };
        if let Some(first) = items.first() {
            summary.total = first.total;
            summary.complete = first.complete;
            summary.active = first.active;
            summary.pending = first.pending;
            summary.failed = first.failed;
            summary.missing = first.missing;
            summary.not_queued = first.not_queued;
        }
        summary.items = items;
        summary
    }
}

async fn project(
    db: &mut SqliteConnection,
    user: &str,
    kind: Kind,
    now: i64,
    lyrics_enabled: bool,
) -> Result<Summary, AuthFailure> {
    let rows = match kind {
        Kind::Lyrics => {
            if !lyrics_enabled {
                return Ok(Summary::default());
            }
            sqlx::query_as(concat!(
                include_str!("media_work/scope.sql"),
                include_str!("media_work/lyrics.sql"),
                include_str!("media_work/sample.sql"),
            ))
            .bind(user)
            .bind(now.saturating_sub(60_000))
            .fetch_all(&mut *db)
            .await?
        }
        Kind::Embeddings => {
            let Some(model) = embedding_analysis::active_model(db).await? else {
                return Ok(Summary::default());
            };
            let model_slot = slot(&model.id, &model.version);
            sqlx::query_as(concat!(
                include_str!("media_work/scope.sql"),
                include_str!("media_work/embeddings.sql"),
                include_str!("media_work/sample.sql"),
            ))
            .bind(user)
            .bind(model.id)
            .bind(model.version)
            .bind(model.dim)
            .bind(now)
            .bind(model_slot)
            .fetch_all(&mut *db)
            .await?
        }
    };
    Ok(Summary::enabled(rows))
}

async fn read(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(kind) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = catalog.database.begin().await?;
    let account = require_active(&mut *tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let summary = project(
        &mut tx,
        &account.user_id,
        Kind::try_from(kind.as_str())?,
        now,
        crate::storage_coordination::shared_lyrics_enabled(),
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!(summary))))
}

#[cfg(test)]
mod tests;

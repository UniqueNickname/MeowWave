//! Bounded reference resolution. Snapshot data is optional, never part of sync.
use std::{
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use super::{resolve_track, Catalog, Track};
use crate::auth::{local_peer, require_active, AuthFailure};

mod canonical;
pub use canonical::verified_recommendation_links;
pub(super) mod snapshot;

const MAX_BATCH: usize = 16;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "kind", deny_unknown_fields)]
enum RecordingRef {
    Canonical {
        recording_id: Uuid,
    },
    Catalog {
        namespace: Namespace,
        external_id: String,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Namespace {
    Spotify,
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Intent {
    #[default]
    Preview,
    Like,
    Playlist,
    Download,
    History,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Request {
    refs: Vec<RecordingRef>,
    #[serde(default)]
    intent: Intent,
}

#[derive(Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum ResultItem {
    Canonical {
        recording: Box<Track>,
        revision: i64,
        provisional: bool,
    },
    CatalogOnly {
        snapshot_id: String,
        title: String,
        artist: Option<String>,
        album: Option<String>,
        duration_ms: Option<i64>,
        explicit: Option<bool>,
    },
    Ambiguous,
    Missing,
    SnapshotUnavailable,
}

#[derive(Serialize)]
struct Item {
    #[serde(rename = "ref")]
    reference: RecordingRef,
    #[serde(flatten)]
    result: ResultItem,
}

#[derive(Serialize)]
struct ResponseBody {
    items: Vec<Item>,
}

enum Seed {
    Unavailable,
    Missing,
    Found {
        row: snapshot::Row,
        unique_isrc: bool,
    },
}

pub(super) fn valid_external_id(id: &str) -> bool {
    id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

impl Runtime {
    pub(super) async fn open_snapshot(&self) -> Option<snapshot::Snapshot> {
        snapshot::Snapshot::open(self.snapshot_root.as_deref()?).await
    }

    pub(super) fn has_snapshot_configuration(&self) -> bool {
        self.snapshot_root.is_some()
    }

    pub(super) fn search_permit(&self) -> Result<tokio::sync::SemaphorePermit<'_>, AuthFailure> {
        self.snapshot_readers
            .try_acquire()
            .map_err(|_| AuthFailure::Unavailable)
    }
}

pub(crate) fn configured_root() -> Option<PathBuf> {
    // Separate, explicit opt-in for serving to authenticated MeowWave peers.
    // Permitting a local build alone does not grant distribution rights.
    if std::env::var("MEOWWAVE_CATALOG_SERVE_LOCAL").as_deref() != Ok("1") {
        return None;
    }
    std::env::var_os("MEOWWAVE_CATALOG_PATH")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
}

pub(super) struct Runtime {
    snapshot_root: Option<PathBuf>,
    snapshot_readers: tokio::sync::Semaphore,
    attempts: Mutex<crate::rate_limit::Limiter<String>>,
}

impl Default for Runtime {
    fn default() -> Self {
        Self {
            snapshot_root: None,
            snapshot_readers: tokio::sync::Semaphore::new(4),
            attempts: Mutex::default(),
        }
    }
}

impl Runtime {
    #[cfg(test)]
    pub(in crate::catalog) fn for_snapshot_test(root: PathBuf) -> Self {
        Self {
            snapshot_root: Some(root),
            ..Self::default()
        }
    }

    pub(super) fn configured() -> Self {
        Self {
            snapshot_root: configured_root(),
            ..Self::default()
        }
    }
}

pub(super) fn routes() -> axum::Router<Arc<Catalog>> {
    axum::Router::new().route(
        "/v1/catalog/identity/resolve",
        axum::routing::post(resolve_batch),
    )
}

// Read the canonical database first. Exact canonical hits, including
// ambiguous links, have no reason to open the external snapshot at all.
async fn snapshot_misses(
    db: &mut SqliteConnection,
    refs: &[RecordingRef],
) -> Result<Vec<bool>, AuthFailure> {
    let mut result = Vec::with_capacity(refs.len());
    for reference in refs {
        let miss = match reference {
            RecordingRef::Catalog { external_id, .. } => {
                !canonical::has_exact(db, external_id).await?
            }
            RecordingRef::Canonical { .. } => false,
        };
        result.push(miss);
    }
    Ok(result)
}

async fn resolve_batch(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    input: Result<Json<Request>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(request) = input.map_err(|_| AuthFailure::Validation)?;
    if !(1..=MAX_BATCH).contains(&request.refs.len()) || request.refs.iter().any(
        |r| matches!(r, RecordingRef::Catalog { external_id, .. } if !valid_external_id(external_id)),
    ) {
        return Err(AuthFailure::Validation);
    }
    let materialize = !matches!(request.intent, Intent::Preview);
    let account = require_active(&catalog.database, &headers).await?;
    catalog
        .local_identity
        .attempts
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(account.user_id, 60, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    let misses = {
        let mut connection = catalog.database.acquire().await?;
        snapshot_misses(&mut connection, &request.refs).await?
    };
    let mut snapshot = None;
    let permit =
        if misses.iter().any(|miss| *miss) && catalog.local_identity.has_snapshot_configuration() {
            // Catalog-only contention must not block an already-known UUID.
            match catalog.local_identity.search_permit() {
                Ok(permit) => {
                    snapshot = catalog.local_identity.open_snapshot().await;
                    Some(permit)
                }
                Err(_) => None,
            }
        } else {
            None
        };
    let mut seeds = Vec::with_capacity(request.refs.len());
    for (reference, miss) in request.refs.iter().zip(misses) {
        seeds.push(match (reference, snapshot.as_mut().filter(|_| miss)) {
            (RecordingRef::Catalog { external_id, .. }, Some(view)) => {
                match view.track(external_id).await {
                    Ok(Some(row)) => {
                        let unique_isrc = match &row.isrc {
                            Some(isrc) => view.unique_isrc(isrc).await.unwrap_or(false),
                            None => false,
                        };
                        Seed::Found { row, unique_isrc }
                    }
                    Ok(None) => Seed::Missing,
                    Err(_) => Seed::Unavailable,
                }
            }
            _ => Seed::Unavailable,
        });
    }
    let snapshot_id = snapshot.as_ref().map(|view| view.id.clone());
    drop(snapshot);
    drop(permit);
    let mut tx = if materialize {
        catalog.database.begin_with("BEGIN IMMEDIATE").await?
    } else {
        catalog.database.begin().await?
    };
    require_active(&mut *tx, &headers).await?;
    let mut items = Vec::with_capacity(seeds.len());
    for (reference, seed) in request.refs.into_iter().zip(seeds) {
        let result = resolve_one(
            &mut tx,
            &reference,
            seed,
            snapshot_id.as_deref(),
            materialize,
        )
        .await?;
        items.push(Item { reference, result });
    }
    tx.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(ResponseBody { items }),
    )
        .into_response())
}

async fn canonical_result(
    db: &mut SqliteConnection,
    recording: Box<Track>,
) -> Result<ResultItem, AuthFailure> {
    let revision = canonical::revision(db, recording.id).await?;
    let provisional = canonical::provisional(db, recording.id).await?;
    Ok(ResultItem::Canonical {
        recording,
        revision,
        provisional,
    })
}

async fn resolve_one(
    db: &mut SqliteConnection,
    reference: &RecordingRef,
    seed: Seed,
    snapshot_id: Option<&str>,
    materialize: bool,
) -> Result<ResultItem, AuthFailure> {
    let RecordingRef::Catalog { external_id, .. } = reference else {
        let RecordingRef::Canonical { recording_id } = reference else {
            unreachable!()
        };
        return match resolve_track(db, &recording_id.to_string()).await? {
            Some(track) => canonical_result(db, Box::new(track)).await,
            None => Ok(ResultItem::Missing),
        };
    };
    match canonical::exact(db, external_id).await? {
        canonical::Exact::Verified(track) => return canonical_result(db, track).await,
        canonical::Exact::Unverified => return Ok(ResultItem::Ambiguous),
        canonical::Exact::Missing => {}
    }
    let (row, unique_isrc) = match seed {
        Seed::Unavailable => return Ok(ResultItem::SnapshotUnavailable),
        Seed::Missing => return Ok(ResultItem::Missing),
        Seed::Found { row, unique_isrc } => (row, unique_isrc),
    };
    let snapshot_id = snapshot_id.ok_or(AuthFailure::Unavailable)?;
    match canonical::match_isrc(db, &row, unique_isrc).await? {
        canonical::Match::Ambiguous => return Ok(ResultItem::Ambiguous),
        canonical::Match::Verified(track) => {
            if materialize {
                canonical::remember(db, external_id, track.id, &row, snapshot_id, false).await?;
            }
            return canonical_result(db, track).await;
        }
        canonical::Match::Missing => {}
    }
    if materialize {
        let track = canonical::create(db, external_id, &row, snapshot_id).await?;
        return canonical_result(db, Box::new(track)).await;
    }
    Ok(ResultItem::CatalogOnly {
        snapshot_id: snapshot_id.to_owned(),
        title: row.title,
        artist: row.artist_display,
        album: row.album_display,
        duration_ms: row.duration_ms,
        explicit: row.explicit,
    })
}

#[cfg(test)]
mod tests;

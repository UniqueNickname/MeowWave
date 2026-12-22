mod audio_features;
// Персональные подборки, радио и потоки рекомендаций. Снимки подборок создаются
// лениво при первом обращении к списку в текущем слоте и публикуются однократно
// (детерминированный id снимка), потоки волны и радио живут сессией с TTL и
// пополняются батчами по expected_revision с идемпотентным повтором ответа.

use std::sync::Arc;

use axum::{
    extract::DefaultBodyLimit,
    routing::{get, post},
    Router,
};
use chacha20poly1305::XChaCha20Poly1305;
use sqlx::SqlitePool;

mod collections;
mod config;
mod generation;
mod issuances;
mod models;
mod pagination;
mod pipeline;
mod radio;
mod responses;
mod selection;
pub(crate) mod settings;
mod slots;
pub(crate) mod snapshot_retry;
mod streams;
pub(crate) mod tuning;

pub(crate) use pipeline::{Candidate, CONFIG_VERSION};

use collections::{list_collection_items, list_collections, save_collection, save_radio};
use radio::list_radios;
use streams::{next_batch, start_stream};

#[cfg(test)]
pub(crate) use collections::ensure_runs;
pub(crate) use collections::{
    ensure_scheduled_runs, prepare_scheduled_standard, read_collection_metadata,
};
pub(crate) use models::{CollectionKind, SeedKind};
#[cfg(test)]
pub(crate) use radio::refresh_radio_seeds;
pub(crate) use radio::refresh_scheduled_radio_seeds;
pub(crate) use radio::{lifecycle as radio_lifecycle, snapshot as radio_snapshot};
pub(crate) use slots::current_slots;

struct Recommendations {
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
    catalog: Arc<crate::catalog::Catalog>,
    scheduled_only: bool,
}

pub(crate) fn router(
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
    catalog: Arc<crate::catalog::Catalog>,
    scheduled_only: bool,
) -> Router {
    Router::new()
        .route("/v1/me/recommendations/collections", get(list_collections))
        .route(
            "/v1/me/recommendations/collections/{collection_id}/items",
            get(list_collection_items),
        )
        .route(
            "/v1/me/recommendations/collections/{collection_id}/playlist",
            post(save_collection),
        )
        .route("/v1/me/recommendations/radios", get(list_radios))
        .route(
            "/v1/me/recommendations/radios/{station_id}/snapshots/{revision}/playlist",
            post(save_radio),
        )
        .route("/v1/me/recommendations/streams", post(start_stream))
        .route(
            "/v1/me/recommendations/streams/{stream_id}/next",
            post(next_batch),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(Arc::new(Recommendations {
            database,
            cursor,
            catalog,
            scheduled_only,
        }))
}

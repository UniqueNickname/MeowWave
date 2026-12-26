use crate::auth::OfflineGrant;
use axum::{
    extract::DefaultBodyLimit,
    routing::{delete, get, post, put},
    Router,
};
use chacha20poly1305::XChaCha20Poly1305;
use sqlx::SqlitePool;
use std::sync::Arc;

mod admin;
mod android_download_requests;
mod artwork_override;
mod background_artwork;
mod client_priority;
mod complete;
mod delete;
pub(crate) mod download;
pub(crate) mod download_requests;
mod download_status;
mod fallback;
mod inventory;
mod lyrics;
mod media;
mod monochrome_session;
mod node_admin;
mod nodes;
mod online_cache;
mod plan;
mod playback;
mod provenance;
mod quality_measurements;
mod quality_upgrade;
mod queue;
mod queue_admin;
mod read;
mod statistics;
pub(crate) use lyrics::enabled as shared_lyrics_enabled;
pub(crate) use queue::{
    PRIORITY_AUTO_DOWNLOAD, PRIORITY_IMPORT, PRIORITY_MANUAL_DOWNLOAD, PRIORITY_UPGRADE,
};

struct StorageState {
    database: SqlitePool,
    grant: Arc<OfflineGrant>,
    receipt_cipher: XChaCha20Poly1305,
}
pub(crate) fn router(
    database: SqlitePool,
    grant: Arc<OfflineGrant>,
    receipt_cipher: XChaCha20Poly1305,
) -> Router {
    Router::new()
        .route("/v1/admin/storage/pairings", post(nodes::create_pairing))
        .route("/v1/admin/storage/nodes", get(node_admin::list))
        .route(
            "/v1/admin/storage/nodes/{node_id}",
            put(node_admin::update_node).delete(nodes::revoke),
        )
        .route(
            "/v1/admin/storage/nodes/{node_id}/forget",
            delete(nodes::forget),
        )
        .route("/v1/storage/pair", post(nodes::pair))
        .route("/v1/storage/heartbeat", post(nodes::heartbeat))
        .route(
            "/v1/admin/storage/policy",
            get(admin::get_policy).put(admin::update_policy),
        )
        .route("/v1/admin/storage/source-statistics", get(statistics::read))
        .route(
            "/v1/storage/jobs/source-statistics",
            post(statistics::report::record).layer(DefaultBodyLimit::max(4096)),
        )
        .merge(quality_upgrade::router())
        .merge(queue::router())
        .merge(download::router())
        .merge(download_status::router())
        .merge(android_download_requests::router())
        .merge(monochrome_session::router())
        .merge(queue_admin::router())
        .merge(read::router())
        .merge(playback::router())
        .merge(online_cache::router())
        .merge(artwork_override::router())
        .merge(background_artwork::router())
        .merge(lyrics::router())
        .merge(complete::router())
        .merge(fallback::router())
        .merge(inventory::router())
        .merge(delete::router())
        .with_state(Arc::new(StorageState {
            database,
            grant,
            receipt_cipher,
        }))
}

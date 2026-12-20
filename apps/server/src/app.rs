use std::{io, path::Path, sync::Arc};

use axum::{extract::DefaultBodyLimit, Router};
use sqlx::SqlitePool;

use crate::{
    auth::{OfflineGrant, PasswordChecks},
    catalog::Catalog,
    config::ServerConfig,
};

pub async fn auth_router(database: SqlitePool, signing_key_path: &Path) -> io::Result<Router> {
    build_router(database, signing_key_path, false)
        .await
        .map(|(router, _)| router)
}

/// Production shares one catalog between the HTTP API and background scheduler.
pub async fn auth_router_with_scheduler(
    database: SqlitePool,
    signing_key_path: &Path,
    config: ServerConfig,
) -> io::Result<(Router, crate::Scheduler)> {
    let (router, catalog) = build_router(database.clone(), signing_key_path, true).await?;
    let task = crate::scheduler::start(database, config, catalog);
    Ok((router, task))
}

async fn build_router(
    database: SqlitePool,
    signing_key_path: &Path,
    scheduled_only: bool,
) -> io::Result<(Router, Arc<Catalog>)> {
    let grant = Arc::new(OfflineGrant::open(signing_key_path)?);
    let password_checks = Arc::new(PasswordChecks::default());
    let catalog_cursor = grant.receipt_cipher(b"meowwave/catalog-cursor/v1")?;
    let (catalog, catalog_state) = crate::catalog::router(database.clone(), catalog_cursor);
    let playlist_cursor = grant.receipt_cipher(b"meowwave/playlist-cursor/v1")?;
    let playlists = crate::playlists::router(database.clone(), playlist_cursor);
    let imports = crate::imports::router(database.clone());
    let collection_cursor = grant.receipt_cipher(b"meowwave/collection-cursor/v1")?;
    let collections = crate::collection::router(database.clone(), collection_cursor);
    let sync_cursor = grant.receipt_cipher(b"meowwave/sync-cursor/v1")?;
    let sync = crate::sync::router(database.clone(), sync_cursor);
    let recommendation_cursor = grant.receipt_cipher(b"meowwave/recommendation-cursor/v1")?;
    let recommendations = crate::recommendations::router(
        database.clone(),
        recommendation_cursor,
        Arc::clone(&catalog_state),
        scheduled_only,
    );

    // Storage, admin and backups share the pre-existing receipt namespace.
    let receipt_cipher = grant.receipt_cipher(b"meowwave/admin-action-receipt/v1")?;
    let auth = crate::auth::router(
        database.clone(),
        Arc::clone(&grant),
        Arc::clone(&password_checks),
    )
    .await?;
    let admin = crate::admin::router(
        database.clone(),
        &grant,
        password_checks,
        receipt_cipher.clone(),
    )?;
    let backups = crate::backups::router(database.clone(), &grant, receipt_cipher.clone())?;
    let preferences = crate::preferences::router(database.clone());
    let sources = crate::source_policy::router(database.clone());
    let storage = crate::storage_coordination::router(database, grant, receipt_cipher);

    let router = Router::new()
        .merge(auth)
        .merge(admin)
        .merge(backups)
        .merge(preferences)
        .merge(sources)
        .merge(storage)
        .layer(DefaultBodyLimit::max(8192))
        .merge(catalog)
        .merge(collections)
        .merge(playlists)
        .merge(imports)
        .merge(recommendations)
        .merge(sync);
    Ok((router, catalog_state))
}

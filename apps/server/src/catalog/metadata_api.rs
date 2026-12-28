mod album_recordings;
mod artist_deduplication;
mod artist_release_visibility;
pub(super) mod discovery;
mod import_lookup;
mod manual_artist_identity;
mod manual_release_identity;
mod release_decisions;
mod yandex_import;
use meowwave_native_music::discovery_id::Entity as DiscoveryEntity;
use std::{net::SocketAddr, sync::Arc, time::Duration};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use uuid::Uuid;

use super::{album_identity, artist_identity, release_import, Catalog};
use crate::{
    auth::{local_peer, require_active, AuthFailure},
    metadata::{
        aliases,
        deezer::{DiscoveryQuery, DiscoveryResult, Scope},
        DiscoveryScope, MetadataError,
    },
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchQuery {
    title: String,
    artist: Option<String>,
    offset: Option<u16>,
    scope: Option<DiscoveryScope>,
}

// Read-only catalog requests are authenticated, but not charged to an
// account quota. Upstream adapters enforce their own admission and backoff.
async fn authenticate(
    catalog: &Catalog,
    source: SocketAddr,
    headers: &HeaderMap,
) -> Result<String, AuthFailure> {
    local_peer(source)?;
    let mut tx = catalog.database.begin().await?;
    let account = require_active(&mut *tx, headers).await?;
    tx.commit().await?;
    Ok(account.user_id)
}

async fn charge_import(
    catalog: &Catalog,
    source: SocketAddr,
    headers: &HeaderMap,
) -> Result<(), AuthFailure> {
    let user = authenticate(catalog, source, headers).await?;
    consume_import(catalog, user)
}

fn consume_import(catalog: &Catalog, user: String) -> Result<(), AuthFailure> {
    catalog
        .metadata_import_attempts
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(user, 10, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)
}

fn failure(error: MetadataError) -> AuthFailure {
    // Do not log request URLs, search terms, provider payloads or contacts.
    eprintln!("Metadata request failed: {error}");
    match error {
        MetadataError::Invalid => AuthFailure::Validation,
        MetadataError::RetryAfter(seconds) => AuthFailure::RateLimited(seconds),
        MetadataError::Busy | MetadataError::RateLimited => AuthFailure::RateLimited(60),
        _ => AuthFailure::Unavailable,
    }
}

pub(super) async fn search(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    query: Result<Query<SearchQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    authenticate(&catalog, source, &headers).await?;
    let provider = catalog.metadata.as_ref().ok_or(AuthFailure::Unavailable)?;
    let offset = query.offset.unwrap_or(0);
    let result = if let Some(scope) = query.scope {
        if query.artist.is_some() {
            return Err(AuthFailure::Validation);
        }
        provider.discover(&query.title, scope, offset).await
    } else {
        provider
            .search_recordings(&query.title, query.artist.as_deref(), offset)
            .await
    }
    .map_err(failure)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response())
}

#[derive(Deserialize)]
pub(super) struct ConfirmationQuery {
    #[serde(default)]
    collection_import: bool,
}

pub(super) async fn import_release(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<ConfirmationQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let Path(mbid) = path.map_err(|_| AuthFailure::Validation)?;
    let user = authenticate(&catalog, source, &headers).await?;
    let existing: Option<String> = sqlx::query_scalar(
        "SELECT x.release_id FROM catalog_external_ids x
         JOIN releases r ON r.id=x.release_id
         WHERE x.provider='musicbrainz' AND x.entity_kind='release'
           AND x.external_id=? AND x.verified=1",
    )
    .bind(mbid.to_string())
    .fetch_optional(&catalog.database)
    .await?;
    if let Some(id) = existing {
        return Ok(release_response(
            Uuid::parse_str(&id).map_err(|_| AuthFailure::Unavailable)?,
        ));
    }
    use meowwave_native_music::provider_registry::central::SourceId;
    if query.collection_import {
        import_lookup::require_installed(&catalog, SourceId::Musicbrainz).await?;
    }
    consume_import(&catalog, user)?;
    let provider = catalog.metadata.as_ref().ok_or(AuthFailure::Unavailable)?;
    // Only server-fetched metadata, never a client-supplied track list.
    let result = provider.release(mbid).await.map_err(failure)?;
    if result.stale {
        return Err(AuthFailure::Unavailable);
    }
    let release = result.data.ok_or(AuthFailure::ReleaseNotFound)?;
    if release.status.as_deref() != Some("Official") {
        return Err(AuthFailure::Validation);
    }
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, &headers).await?;
    if query.collection_import {
        import_lookup::require_source(&mut tx, SourceId::Musicbrainz).await?;
    }
    let id = release_import::import(&mut tx, &release).await?;
    tx.commit().await?;
    Ok(release_response(id))
}

fn release_response(id: Uuid) -> Response {
    (
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"release_id": id})),
    )
        .into_response()
}

/// Queue a bounded refresh without calling a provider in the HTTP request.
pub(super) async fn refresh_recording(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    charge_import(&catalog, source, &headers).await?;
    if catalog.metadata.is_none() {
        return Err(AuthFailure::Unavailable);
    }
    let now = crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut db = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *db, &headers).await?;
    let track = super::resolve_track(&mut db, &id.to_string())
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    let state = super::enrichment::request(&mut db, &track.id.to_string(), now).await?;
    db.commit().await?;
    Ok((
        axum::http::StatusCode::ACCEPTED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(state),
    )
        .into_response())
}

/// External catalog candidates are not canonical records and carry no audio URLs.
pub(super) async fn discover(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    query: Result<Query<DiscoveryQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let started = std::time::Instant::now();
    let scope = query.scope;
    if crate::metadata::debug_enabled() {
        eprintln!("Metadata discovery: scope={scope:?} stage=start");
    }
    if let Err(error) = authenticate(&catalog, source, &headers).await {
        eprintln!(
            "Metadata discovery: scope={scope:?} stage=authorization error={error:?} elapsed_ms={}",
            started.elapsed().as_millis()
        );
        return Err(error);
    }
    let result = discovery::artist_page_cache::resolve(catalog, query)
        .await
        .map_err(failure)?;
    if crate::metadata::debug_enabled() {
        eprintln!(
            "Metadata discovery: scope={scope:?} stage=complete elapsed_ms={} partial={}",
            started.elapsed().as_millis(),
            result.partial
        );
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(result)).into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArtistImportQuery {
    #[serde(default)]
    radio: bool,
}

pub(super) async fn import_artist(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<ArtistImportQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    let Path(provider_id) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    if !DiscoveryEntity::Artist.valid(&provider_id) {
        return Err(AuthFailure::Validation);
    }
    charge_import(&catalog, source, &headers).await?;
    if query.radio && DiscoveryEntity::Artist.scoped(&provider_id).is_none() {
        let identity =
            super::recommendation_artists::prepare(&catalog, &provider_id, &headers).await?;
        return Ok(([(header::CACHE_CONTROL, "no-store")], Json(identity)).into_response());
    }
    {
        let mut tx = catalog.database.begin().await?;
        require_active(&mut *tx, &headers).await?;
        let existing = artist_identity::by_discovery(&mut tx, &provider_id).await?;
        tx.commit().await?;
        if let Some(identity) = existing {
            return Ok(([(header::CACHE_CONTROL, "no-store")], Json(identity)).into_response());
        }
    }
    let artist = if DiscoveryEntity::Artist.scoped(&provider_id).is_some() {
        discovery::scoped_page(&catalog, Scope::Artist, &provider_id)
            .await
            .map_err(failure)?
            .artists
            .into_iter()
            .find(|item| item.id == provider_id)
            .ok_or(AuthFailure::ArtistNotFound)?
    } else {
        catalog
            .discovery
            .as_ref()
            .ok_or(AuthFailure::Unavailable)?
            .artist_identity(&provider_id)
            .await
            .map_err(failure)?
    };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, &headers).await?;
    let identity = artist_identity::import(&mut tx, artist).await?;
    tx.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(identity)).into_response())
}

pub(super) async fn import_album(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(provider_id) = path.map_err(|_| AuthFailure::Validation)?;
    if !DiscoveryEntity::Album.valid(&provider_id) {
        return Err(AuthFailure::Validation);
    }
    local_peer(source)?;
    {
        let mut tx = catalog.database.begin().await?;
        require_active(&mut *tx, &headers).await?;
        let existing = album_identity::existing(&mut tx, &provider_id).await?;
        tx.commit().await?;
        if let Some(release) = existing {
            return Ok(([(header::CACHE_CONTROL, "no-store")], Json(release)).into_response());
        }
    }
    charge_import(&catalog, source, &headers).await?;
    let album = if DiscoveryEntity::Album.scoped(&provider_id).is_some() {
        discovery::scoped_page(&catalog, Scope::Release, &provider_id)
            .await
            .map_err(failure)?
            .albums
            .into_iter()
            .find(|item| item.id == provider_id)
            .ok_or(AuthFailure::ReleaseNotFound)?
    } else {
        catalog
            .discovery
            .as_ref()
            .ok_or(AuthFailure::Unavailable)?
            .album_identity(&provider_id)
            .await
            .map_err(failure)?
    };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, &headers).await?;
    let release = album_identity::import(&mut tx, album).await?;
    tx.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(release)).into_response())
}

pub(super) fn recording_routes() -> axum::Router<Arc<Catalog>> {
    axum::Router::new()
        .route(
            "/v1/catalog/metadata/recordings",
            axum::routing::get(search),
        )
        .route("/v1/catalog/discovery", axum::routing::get(discover))
        .route(
            "/v1/catalog/artists/{artist_id}/albums/{provider_id}/artwork",
            axum::routing::get(super::artwork::album_card),
        )
        .route(
            "/v1/catalog/discovery/albums/{provider_id}/import-recordings",
            axum::routing::post(album_recordings::import),
        )
        .route(
            "/v1/me/artist-discographies/{id}/release-visibility",
            axum::routing::get(artist_release_visibility::read),
        )
        .route(
            "/v1/me/artist-discographies/{id}/release-visibility/{release_id}",
            axum::routing::put(artist_release_visibility::write),
        )
        .route(
            "/v1/admin/exact-artist-links/{id}/preview",
            axum::routing::post(manual_artist_identity::preview),
        )
        .route(
            "/v1/admin/exact-artist-links/{id}",
            axum::routing::post(manual_artist_identity::confirm),
        )
        .route(
            "/v1/admin/artist-release-equivalences/{id}/preview",
            axum::routing::post(manual_release_identity::preview),
        )
        .route(
            "/v1/admin/artist-release-equivalences/{id}",
            axum::routing::post(manual_release_identity::confirm),
        )
        .route(
            "/v1/admin/artist-release-equivalences/{id}/revoke",
            axum::routing::post(manual_release_identity::revoke),
        )
        .route(
            "/v1/catalog/import-metadata",
            axum::routing::get(import_lookup::providers),
        )
        .route(
            "/v1/catalog/import-metadata/{source}",
            axum::routing::get(import_lookup::lookup),
        )
        .route(
            "/v1/admin/artist-deduplication",
            axum::routing::post(artist_deduplication::analyze),
        )
        .route(
            "/v1/catalog/import/yandex/analyze",
            axum::routing::post(yandex_import::analyze),
        )
        .route(
            "/v1/catalog/discovery/recordings/{provider_id}/import",
            axum::routing::post(import_recording),
        )
}

/// Explicit import of one recording, using only metadata fetched by the server.
pub(super) async fn import_recording(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<String>, PathRejection>,
    query: Result<Query<ConfirmationQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let Path(provider_id) = path.map_err(|_| AuthFailure::Validation)?;
    if !DiscoveryEntity::Track.valid(&provider_id) {
        return Err(AuthFailure::Validation);
    }
    let user = authenticate(&catalog, source, &headers).await?;
    let id = super::recommendation_artists::discovery_recording_id(&provider_id);
    {
        let mut tx = catalog.database.begin().await?;
        if let Some(track) = super::resolve_track(&mut tx, &id).await? {
            let imported: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM metadata_evidence
                 WHERE kind='recording' AND entity_id IN (?, ?) AND field='metadata' AND origin IN ('deezer','bandcamp','netease','khinsider','monochrome')
                   AND json_extract(value, '$.discovery_id')=?)",
            )
            .bind(&id)
            .bind(track.id.to_string())
            .bind(&provider_id)
            .fetch_one(&mut *tx)
            .await?;
            if imported {
                tx.commit().await?;
                return Ok(([(header::CACHE_CONTROL, "no-store")], Json(track)).into_response());
            }
        }
        tx.commit().await?;
    }
    let provider = import_lookup::source_of_recording(&provider_id);
    if query.collection_import {
        import_lookup::require_installed(&catalog, provider).await?;
    }
    consume_import(&catalog, user)?;
    let result = discovery::resolve(
        &catalog,
        DiscoveryQuery {
            q: None,
            scope: Scope::Recording,
            id: Some(provider_id.clone()),
            offset: 0,
        },
    )
    .await
    .map_err(failure)?;
    if result.partial {
        return Err(AuthFailure::Unavailable);
    }
    let track = result
        .tracks
        .into_iter()
        .find(|track| track.id == provider_id)
        .ok_or(AuthFailure::TrackNotFound)?;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, &headers).await?;
    if query.collection_import {
        import_lookup::require_source(&mut tx, provider).await?;
    }
    super::recommendation_artists::import_recording(
        &mut tx,
        track,
        crate::auth::now_ms().ok_or(AuthFailure::Unavailable)?,
    )
    .await?;
    let recording = super::resolve_track(&mut tx, &id)
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    tx.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(recording)).into_response())
}

#[cfg(test)]
mod tests;

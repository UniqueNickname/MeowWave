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
        DiscoveryScope, MetadataError, MusicBrainz,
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

async fn charge(
    catalog: &Catalog,
    source: SocketAddr,
    headers: &HeaderMap,
) -> Result<(), AuthFailure> {
    charge_metadata(catalog, source, headers, false).await
}

async fn charge_metadata(
    catalog: &Catalog,
    source: SocketAddr,
    headers: &HeaderMap,
    recording_details: bool,
) -> Result<(), AuthFailure> {
    local_peer(source)?;
    let mut tx = catalog.database.begin().await?;
    let account = require_active(&mut *tx, headers).await?;
    tx.commit().await?;
    let (limiter, limit) = if recording_details {
        (&catalog.discovery_recording_attempts, 60)
    } else {
        (&catalog.metadata_attempts, 10)
    };
    limiter
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(account.user_id, limit, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    Ok(())
}

async fn authorize<'a>(
    catalog: &'a Catalog,
    source: SocketAddr,
    headers: &HeaderMap,
) -> Result<&'a MusicBrainz, AuthFailure> {
    charge(catalog, source, headers).await?;
    catalog.metadata.as_ref().ok_or(AuthFailure::Unavailable)
}

fn failure(error: MetadataError) -> AuthFailure {
    // Do not log request URLs, search terms, provider payloads or contacts.
    eprintln!("Metadata request failed: {error}");
    match error {
        MetadataError::Invalid => AuthFailure::Validation,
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
    let provider = authorize(&catalog, source, &headers).await?;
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

pub(super) async fn import_release(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    let Path(mbid) = path.map_err(|_| AuthFailure::Validation)?;
    let provider = authorize(&catalog, source, &headers).await?;
    // Only server-fetched metadata, never a client-supplied track list.
    let result = provider.release(mbid).await.map_err(failure)?;
    if result.stale {
        return Err(AuthFailure::Unavailable);
    }
    let release = result.data.ok_or(AuthFailure::ReleaseNotFound)?;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, &headers).await?;
    let id = release_import::import(&mut tx, &release).await?;
    tx.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"release_id": id})),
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
    let recording_details =
        query.id.is_some() && matches!(query.scope, Scope::Recording | Scope::RecordingAliases);
    let started = std::time::Instant::now();
    let scope = query.scope;
    if crate::metadata::debug_enabled() {
        eprintln!("Metadata discovery: scope={scope:?} stage=start");
    }
    if let Err(error) = charge_metadata(&catalog, source, &headers, recording_details).await {
        eprintln!(
            "Metadata discovery: scope={scope:?} stage=authorization_or_quota error={error:?} elapsed_ms={}",
            started.elapsed().as_millis()
        );
        return Err(error);
    }
    let provider = catalog.discovery.as_ref().ok_or_else(|| {
        eprintln!("Metadata discovery: scope={scope:?} stage=provider_disabled");
        AuthFailure::Unavailable
    })?;
    let result = if matches!(query.scope, Scope::RecordingAliases) {
        query.validate().map_err(failure)?;
        let id = query.id.as_deref().ok_or(AuthFailure::Validation)?;
        let track = aliases::resolve(&catalog.database, provider, catalog.metadata.as_ref(), id)
            .await
            .map_err(failure)?;
        DiscoveryResult {
            tracks: vec![track],
            ..Default::default()
        }
    } else {
        provider.discover(query).await.map_err(|error| {
            eprintln!(
                "Metadata discovery: scope={scope:?} stage=provider error={error} elapsed_ms={}",
                started.elapsed().as_millis()
            );
            failure(error)
        })?
    };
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
    if !(1..=20).contains(&provider_id.len())
        || provider_id.starts_with('0')
        || !provider_id.bytes().all(|byte| byte.is_ascii_digit())
    {
        return Err(AuthFailure::Validation);
    }
    charge(&catalog, source, &headers).await?;
    if query.radio {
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
    let provider = catalog.discovery.as_ref().ok_or(AuthFailure::Unavailable)?;
    let artist = provider
        .artist_identity(&provider_id)
        .await
        .map_err(failure)?;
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
    if !(1..=20).contains(&provider_id.len())
        || provider_id.starts_with('0')
        || !provider_id.bytes().all(|byte| byte.is_ascii_digit())
    {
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
    charge(&catalog, source, &headers).await?;
    let provider = catalog.discovery.as_ref().ok_or(AuthFailure::Unavailable)?;
    let album = provider
        .album_identity(&provider_id)
        .await
        .map_err(failure)?;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    require_active(&mut *tx, &headers).await?;
    let release = album_identity::import(&mut tx, album).await?;
    tx.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(release)).into_response())
}

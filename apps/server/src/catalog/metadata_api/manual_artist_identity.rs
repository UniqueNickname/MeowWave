//! Fixed authenticated routes for previewing and confirming one exact provider ID.
use axum::extract::rejection::JsonRejection;
use meowwave_native_music::provider_registry::central::SourceOperation;
use serde_json::json;

use super::*;
use crate::{
    auth::{idempotency_key, now_ms, require_admin},
    catalog::artist_identity_groups::{artist_source, manual},
    metadata::deezer::DiscoveryArtist,
    operations::{audit, respond},
};

const ACTION: &str = "confirm_exact_artist_identity";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Candidate {
    candidate_id: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirm {
    candidate_id: String,
    expected_discovery_ids: Vec<String>,
}

async fn candidate(catalog: &Catalog, key: &str) -> Result<DiscoveryArtist, AuthFailure> {
    let provider = artist_source(key).ok_or(AuthFailure::Validation)?;
    if !crate::metadata::source::metadata_order(&catalog.database, vec![provider])
        .await
        .contains(&provider)
    {
        return Err(AuthFailure::Forbidden);
    }
    let result = if DiscoveryEntity::Artist.scoped(key).is_some() {
        discovery::scoped_page(catalog, Scope::Artist, key)
            .await
            .map_err(failure)?
            .artists
            .into_iter()
            .find(|artist| artist.id == key)
            .ok_or(AuthFailure::ArtistNotFound)?
    } else {
        catalog
            .discovery
            .as_ref()
            .ok_or(AuthFailure::Unavailable)?
            .artist_identity(key)
            .await
            .map_err(failure)?
    };
    if result.id != key {
        return Err(AuthFailure::ArtistNotFound);
    }
    Ok(result)
}

pub(super) async fn preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Candidate>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = catalog.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let current = manual::snapshot(&mut tx, &id.to_string(), &input.candidate_id).await?;
    tx.commit().await?;
    let candidate = candidate(&catalog, &input.candidate_id).await?;
    Ok(respond(
        axum::http::StatusCode::OK,
        Some(
            json!({"candidate_id":candidate.id,"candidate_name":candidate.name,"discovery_ids":current}),
        ),
    ))
}

pub(super) async fn confirm(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Confirm>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let provider = artist_source(&input.candidate_id).ok_or(AuthFailure::Validation)?;
    if input.expected_discovery_ids.is_empty() || input.expected_discovery_ids.len() > 12 {
        return Err(AuthFailure::Validation);
    }
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let root = id.to_string();
    {
        let mut tx = catalog.database.begin().await?;
        let (actor, _) = require_admin(&mut *tx, &headers).await?;
        if replay(&mut tx, &actor, &request, &root, &input.candidate_id).await? {
            return Ok(confirmed(&input.candidate_id));
        }
        if manual::snapshot(&mut tx, &root, &input.candidate_id).await?
            != input.expected_discovery_ids
        {
            return Err(AuthFailure::SyncConflict);
        }
        tx.commit().await?;
    }
    let artist = candidate(&catalog, &input.candidate_id).await?;
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, _) = require_admin(&mut *tx, &headers).await?;
    if replay(&mut tx, &actor, &request, &root, &input.candidate_id).await? {
        return Ok(confirmed(&input.candidate_id));
    }
    if !crate::source_policy::in_transaction(&mut tx)
        .await?
        .allows(SourceOperation::Metadata, provider)
    {
        return Err(AuthFailure::Forbidden);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let member =
        manual::confirm(&mut tx, &root, &input.expected_discovery_ids, artist, now).await?;
    audit(&mut tx, &actor, ACTION, "artist", &member, &request, now).await?;
    tx.commit().await?;
    Ok(confirmed(&input.candidate_id))
}

fn confirmed(key: &str) -> Response {
    respond(
        axum::http::StatusCode::OK,
        Some(json!({"candidate_id":key})),
    )
}

async fn replay(
    db: &mut sqlx::SqliteConnection,
    actor: &str,
    request: &str,
    root: &str,
    key: &str,
) -> Result<bool, AuthFailure> {
    let saved: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT m.canonical_id,d.discovery_id FROM audit_log a
         LEFT JOIN artist_identity_members m ON m.member_id=a.target_id
         LEFT JOIN discovery_artist_identities d ON d.artist_id=a.target_id
         WHERE a.actor_id=? AND a.request_id=? AND a.action=? LIMIT 1",
    )
    .bind(actor)
    .bind(request)
    .bind(ACTION)
    .fetch_optional(db)
    .await?;
    match saved {
        Some((Some(previous_root), Some(previous_key)))
            if previous_root == root && previous_key == key =>
        {
            Ok(true)
        }
        Some(_) => Err(AuthFailure::SyncConflict),
        None => Ok(false),
    }
}

#[cfg(test)]
mod tests;

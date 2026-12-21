use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde_json::Value;
use uuid::Uuid;

use super::AdminState;
use crate::{
    auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure},
    catalog::admin_mutations::{self as mutations, ArchiveTarget, Command, Kind},
    operations::{audit, digest_of, replay_guard, respond, save_receipt},
};

const ACTION: &str = "catalog_mutation";
const TARGET: &str = "writable_catalog";

pub(super) async fn read(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<(Kind, Uuid)>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let Path((kind, id)) = path.map_err(|_| AuthFailure::Validation)?;
    let mut result = mutations::read(&mut tx, kind, id).await?;
    if kind == Kind::Recording {
        result = mutations::augment_recording_view(&mut tx, id, result).await?;
    } else if kind == Kind::Artist {
        let members: Vec<String> = sqlx::query_scalar(
            "SELECT member_id FROM artist_identity_members WHERE canonical_id=? ORDER BY member_id",
        )
        .bind(id.to_string())
        .fetch_all(&mut *tx)
        .await?;
        if !members.is_empty() {
            result["identity_members"] = serde_json::json!(members);
        }
        let discovery_ids: Vec<String> = sqlx::query_scalar(
            "SELECT discovery_id FROM canonical_discovery_artist_identities
             WHERE artist_id=? ORDER BY (member_id=artist_id) DESC, discovery_id LIMIT 12",
        )
        .bind(id.to_string())
        .fetch_all(&mut *tx)
        .await?;
        if !discovery_ids.is_empty() {
            result["identity_discovery_ids"] = serde_json::json!(discovery_ids);
        }
    }
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

pub(super) async fn preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<ArchiveTarget>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let Json(target) = input.map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let result = mutations::preview(&mut tx, target, &actor, &device, now).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

pub(super) async fn validate(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let Path(plan) = path.map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let result = mutations::validate(&mut tx, plan, &actor, &device, now).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

pub(super) async fn commit(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<Command>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(command) = input.map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let body = serde_json::to_value(&command).map_err(|_| AuthFailure::Validation)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        ACTION,
        TARGET,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let (status, operation, kind, id, result) = match command {
        Command::Create { entity } => {
            let kind = entity.kind();
            let view = mutations::apply(&mut tx, None, entity, &actor, now).await?;
            let id = view
                .get("id")
                .and_then(Value::as_str)
                .ok_or(AuthFailure::Unavailable)?
                .to_owned();
            (StatusCode::CREATED, "create_catalog_entity", kind, id, view)
        }
        Command::Update {
            id,
            expected_revision,
            entity,
        } => {
            let kind = entity.kind();
            let view =
                mutations::apply(&mut tx, Some((id, expected_revision)), entity, &actor, now)
                    .await?;
            (
                StatusCode::OK,
                "update_catalog_entity",
                kind,
                id.to_string(),
                view,
            )
        }
        Command::SaveAlbum {
            group,
            current_group,
            edition,
            current_edition,
        } => {
            let creating = current_edition.is_none();
            let view = mutations::save_album(
                &mut tx,
                group,
                current_group,
                *edition,
                current_edition,
                &actor,
                now,
            )
            .await?;
            let id = view["id"]
                .as_str()
                .ok_or(AuthFailure::Unavailable)?
                .to_owned();
            let status = if creating {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (status, "save_catalog_album", Kind::Release, id, view)
        }
        Command::SaveRecording {
            recording,
            current_recording,
            placements,
        } => {
            let creating = current_recording.is_none();
            let view = mutations::save_recording(
                &mut tx,
                *recording,
                current_recording,
                placements,
                &actor,
                now,
            )
            .await?;
            let id = view["id"]
                .as_str()
                .ok_or(AuthFailure::Unavailable)?
                .to_owned();
            let status = if creating {
                StatusCode::CREATED
            } else {
                StatusCode::OK
            };
            (status, "save_catalog_recording", Kind::Recording, id, view)
        }
        Command::Deactivate { plan_id } => {
            let (kind, id, view) =
                mutations::apply_archive(&mut tx, plan_id, &actor, &device, now).await?;
            (
                StatusCode::OK,
                "deactivate_catalog_entity",
                kind,
                id.to_string(),
                view,
            )
        }
    };
    audit(&mut tx, &actor, operation, kind.key(), &id, &request, now).await?;
    let digest = digest_of(ACTION, TARGET, &body)?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        ACTION,
        TARGET,
        &digest,
        &result,
        status,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(status, Some(result)))
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ArtistPreview {
    name: String,
    except: Option<Uuid>,
}

pub(super) async fn preview_artist(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<ArtistPreview>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let result = mutations::preview_artist(&mut tx, &input.name, input.except).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

pub(super) async fn preview_recording(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<mutations::PreviewDraft>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let result = mutations::preview_recording(&mut tx, input).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

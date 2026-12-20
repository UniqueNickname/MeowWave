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
use meowwave_native_music::provider_registry::central::SourceSurface;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::AdminState;
use crate::{
    auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure},
    catalog::artwork_override::{self, Choice, Kind, OptionView, Target},
    operations::{audit, digest_of, replay_guard, respond, save_receipt},
};

const ACTION: &str = "catalog_artwork";

#[derive(Serialize)]
struct View {
    revision: i64,
    locked: bool,
    selected: Option<Choice>,
    options: Vec<OptionView>,
}

fn target(path: Result<Path<(Kind, Uuid)>, PathRejection>) -> Result<Target, AuthFailure> {
    let Path((kind, id)) = path.map_err(|_| AuthFailure::Validation)?;
    Ok(Target { kind, id })
}

async fn view(db: &mut sqlx::SqliteConnection, target: Target) -> Result<View, AuthFailure> {
    let current = artwork_override::load(db, target).await?;
    let policy = crate::source_policy::for_surface(db, SourceSurface::Server).await?;
    let options = artwork_override::available(db, target, &policy)
        .await?
        .into_iter()
        .map(|(option, _)| option)
        .collect();
    Ok(View {
        revision: current.revision,
        locked: current.locked,
        selected: current.selection.map(|s| s.choice),
        options,
    })
}

pub(super) async fn get(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<(Kind, Uuid)>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let value = view(&mut tx, target(path)?).await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(serde_json::to_value(value).map_err(|_| AuthFailure::Unavailable)?),
    ))
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case", tag = "operation", deny_unknown_fields)]
enum Edit {
    Select { choice: Choice },
    SetLock { locked: bool },
    Reset,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    revision: i64,
    edit: Edit,
}

pub(super) async fn put(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<(Kind, Uuid)>, PathRejection>,
    input: Result<Json<Change>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let target = target(path)?;
    let key = format!("{}:{}", target.kind.as_str(), target.id);
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let request = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(change) = input.map_err(|_| AuthFailure::Validation)?;
    if change.revision < 0 {
        return Err(AuthFailure::Validation);
    }
    let body = serde_json::to_value(&change).map_err(|_| AuthFailure::Validation)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        ACTION,
        &key,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let current = artwork_override::load(&mut tx, target).await?;
    if current.revision != change.revision {
        return Err(AuthFailure::SyncConflict);
    }
    let (locked, chosen) = match change.edit {
        Edit::Reset => (false, None),
        Edit::SetLock { locked } => (locked, current.selection),
        Edit::Select { choice } => {
            let policy = crate::source_policy::for_surface(&mut tx, SourceSurface::Server).await?;
            let selection = artwork_override::available(&mut tx, target, &policy)
                .await?
                .into_iter()
                .find_map(|(_, item)| (item.choice == choice).then_some(item))
                .ok_or(AuthFailure::Validation)?;
            (current.locked, Some(selection))
        }
    };
    artwork_override::replace(&mut tx, target, change.revision, locked, chosen.as_ref()).await?;
    audit(
        &mut tx,
        &actor,
        "update_catalog_artwork",
        ACTION,
        &key,
        &request,
        now,
    )
    .await?;
    let result =
        serde_json::to_value(view(&mut tx, target).await?).map_err(|_| AuthFailure::Unavailable)?;
    let digest = digest_of(ACTION, &key, &body)?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &request,
        ACTION,
        &key,
        &digest,
        &result,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

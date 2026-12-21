use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::PathRejection, ConnectInfo, Path, State},
    http::{HeaderMap, StatusCode},
    response::Response,
};
use uuid::Uuid;

use super::AdminState;
use crate::{
    auth::{idempotency_key, local_peer, now_ms, require_admin, AuthFailure},
    catalog::artist_identity_groups,
    operations::{audit, respond},
};

pub(super) async fn revoke(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(admin): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(member) = path.map_err(|_| AuthFailure::Validation)?;
    let request = idempotency_key(&headers).ok_or(AuthFailure::Validation)?;
    let mut tx = admin.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, _) = require_admin(&mut *tx, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let member = member.to_string();
    if artist_identity_groups::revoke(&mut tx, &member, now).await? {
        audit(
            &mut tx,
            &actor,
            "revoke_artist_identity",
            "artist",
            &member,
            &request.to_string(),
            now,
        )
        .await?;
    }
    tx.commit().await?;
    Ok(respond(StatusCode::NO_CONTENT, None))
}

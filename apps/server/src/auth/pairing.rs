//! Account pairing is separate from invitation and Storage enrollment. The QR
//! challenge only allows claiming; redeem also requires the claimant secret.
use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::SqliteConnection;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    login::{fresh_token, iso_time, local_peer, token_hash, valid_token, AuthFailure, AuthState},
    now_ms,
    session::{authenticate, Session},
};
use crate::rate_limit::Limiter;

mod claimant;
const TTL_MS: i64 = 120_000;
const RECEIPT_MS: i64 = 30_000;

#[derive(Default)]
pub(super) struct PairingLimits {
    sources: Limiter<IpAddr>,
    claimants: Limiter<Uuid>,
    owners: Limiter<String>,
}

pub(super) fn routes() -> Router<Arc<AuthState>> {
    Router::new()
        .route("/v1/me/device-pairings", post(create))
        .route("/v1/me/device-pairings/{id}", get(status).delete(cancel))
        .route("/v1/me/device-pairings/{id}/approve", post(approve))
        .route("/v1/auth/device-pairings/claim", post(claimant::claim))
        .route("/v1/auth/device-pairings/redeem", post(claimant::redeem))
}

fn response(status: StatusCode, body: Value) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

// Issuer must remain an active, server-authorized desktop session.
async fn desktop_issuer(
    connection: &mut SqliteConnection,
    headers: &HeaderMap,
    now: i64,
) -> Result<Session, AuthFailure> {
    let session = authenticate(&mut *connection, headers, now).await?;
    let windows: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devices WHERE id = ? AND platform = 'windows')",
    )
    .bind(&session.device_id)
    .fetch_one(connection)
    .await?;
    if !windows || !session.desktop_authorized || session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    Ok(session)
}

async fn create(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let issuer = desktop_issuer(&mut tx, &headers, now).await?;
    state
        .pairing_limits
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .owners
        .consume(issuer.user.id.clone(), 5, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    // Bound lifetime and keep at most a single outstanding QR per issuer.
    sqlx::query(
        "DELETE FROM account_pairings WHERE expires_at <= ?1 AND COALESCE(receipt_until, 0) <= ?1",
    )
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query("UPDATE account_pairings SET state = 'cancelled' WHERE issuer_session_id = ? AND state IN ('pending','claimed','approved')")
        .bind(&issuer.session_id).execute(&mut *tx).await?;
    let id = Uuid::new_v4();
    let challenge = fresh_token()?;
    let expires = now + TTL_MS;
    let server_id = super::server_info::identity(&mut *tx).await?;
    sqlx::query("INSERT INTO account_pairings (id,challenge_hash,issuer_session_id,user_version,expires_at,state) VALUES (?,?,?,?,?,'pending')")
        .bind(id.to_string()).bind(token_hash(&challenge)).bind(&issuer.session_id).bind(issuer.user.version).bind(expires)
        .execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(response(
        StatusCode::CREATED,
        json!({"id":id,"server_id":server_id,"challenge": &*challenge,"expires_at":iso_time(expires)?}),
    ))
}

#[derive(sqlx::FromRow)]
struct OwnerView {
    state: String,
    expires_at: i64,
    device_name: Option<String>,
    code: Option<String>,
}

async fn owned(
    connection: &mut SqliteConnection,
    issuer: &Session,
    id: Uuid,
    now: i64,
) -> Result<OwnerView, AuthFailure> {
    sqlx::query_as("SELECT state, expires_at, device_name, code FROM account_pairings WHERE id=? AND issuer_session_id=? AND user_version=? AND expires_at>?")
        .bind(id.to_string()).bind(&issuer.session_id).bind(issuer.user.version).bind(now)
        .fetch_optional(connection).await?.ok_or(AuthFailure::PairingUnavailable)
}

impl OwnerView {
    fn into_response(self) -> Result<Response, AuthFailure> {
        Ok(response(
            StatusCode::OK,
            json!({"state":self.state,"expires_at":iso_time(self.expires_at)?,"device_name":self.device_name,"code":self.code}),
        ))
    }
}

async fn status(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let issuer = desktop_issuer(&mut tx, &headers, now).await?;
    let view = owned(&mut tx, &issuer, id, now).await?;
    tx.commit().await?;
    view.into_response()
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Approval {
    code: String,
}

async fn approve(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Approval>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.code.len() != 6 || !input.code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let issuer = desktop_issuer(&mut tx, &headers, now).await?;
    let mut view = owned(&mut tx, &issuer, id, now).await?;
    if !matches!(view.state.as_str(), "claimed" | "approved")
        || view.code.as_deref() != Some(&input.code)
    {
        return Err(AuthFailure::PairingUnavailable);
    }
    sqlx::query("UPDATE account_pairings SET state='approved' WHERE id=? AND state='claimed'")
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?;
    view.state = "approved".into();
    tx.commit().await?;
    view.into_response()
}

async fn cancel(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let issuer = desktop_issuer(&mut tx, &headers, now).await?;
    let view = owned(&mut tx, &issuer, id, now).await?;
    if view.state == "consumed" {
        return Err(AuthFailure::PairingUnavailable);
    }
    sqlx::query("UPDATE account_pairings SET state='cancelled' WHERE id=?")
        .bind(id.to_string())
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}

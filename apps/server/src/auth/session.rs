use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use sha2::{Digest, Sha256};
use sqlx::SqliteExecutor;
use uuid::Uuid;

use super::{
    login::{local_peer, token_hash, valid_token, AuthFailure, AuthState},
    now_ms, User,
};

#[derive(sqlx::FromRow)]
pub(crate) struct Session {
    pub(crate) session_id: String,
    pub(crate) device_id: String,
    pub(crate) desktop_authorized: bool,
    #[sqlx(flatten)]
    pub(crate) user: User,
    pub(super) deleted: bool,
}

impl Session {
    pub(crate) fn is_desktop_admin(&self) -> bool {
        self.desktop_authorized && self.user.role == "admin" && self.user.status == "active"
    }
}

pub(super) async fn current_user(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&state.database, &headers, now).await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(session.user)).into_response())
}

pub(super) async fn logout(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&state.database, &headers, now).await?;
    sqlx::query("UPDATE sessions SET revoked_at = ? WHERE id = ? AND revoked_at IS NULL")
        .bind(now)
        .bind(session.session_id)
        .execute(&state.database)
        .await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}

pub(crate) async fn authenticate<'e>(
    database: impl SqliteExecutor<'e>,
    headers: &HeaderMap,
    now: i64,
) -> Result<Session, AuthFailure> {
    let token = bearer_token(headers).ok_or(AuthFailure::Expired)?;
    let hash = token_hash(token);

    let fingerprint = deleted_credential_fingerprint(&hash, None);

    // Check deleted-account markers even for expired credentials. They can
    // never authenticate; the remaining branch retains all revocation checks.
    let session: Session = sqlx::query_as(
        "SELECT s.id AS session_id, s.device_id, s.desktop_authorized, u.id, u.username, u.role, u.status, u.version,
                0 AS deleted
         FROM sessions s
         JOIN devices d ON d.id = s.device_id AND d.user_id = s.user_id
         JOIN users u ON u.id = s.user_id
         WHERE s.access_hash = ?1 AND s.access_expires_at > ?2 AND s.expires_at > ?2
           AND s.revoked_at IS NULL AND d.revoked_at IS NULL AND u.status != 'blocked'
         UNION ALL
         SELECT '', '', 0, '', '', '', '', 0, 1
         FROM deleted_account_credentials WHERE fingerprint = ?3
         ORDER BY deleted DESC LIMIT 1",
    )
    .bind(hash)
    .bind(now)
    .bind(fingerprint)
    .fetch_optional(database)
    .await?
    .ok_or(AuthFailure::Expired)?;
    if session.deleted {
        return Err(AuthFailure::AccountDeleted);
    }
    Ok(session)
}

// A domain-separated second digest is not a session authentication hash.
// Refresh markers are additionally bound to the original device.
pub(crate) fn deleted_credential_fingerprint(hash: &[u8], device_id: Option<&str>) -> Vec<u8> {
    let mut digest = Sha256::new();
    digest.update(b"meowwave/deleted-credential/v1");
    match device_id {
        Some(device_id) => {
            digest.update(b"/refresh/");
            digest.update(device_id.as_bytes());
        }
        None => digest.update(b"/access/"),
    }
    digest.update(hash);
    digest.finalize().to_vec()
}

pub(crate) struct ActiveAccount {
    pub(crate) user_id: String,
    pub(crate) device_id: String,
    pub(crate) role: String,
    pub(crate) desktop_authorized: bool,
}

pub(crate) async fn require_active<'e>(
    database: impl SqliteExecutor<'e>,
    headers: &HeaderMap,
) -> Result<ActiveAccount, AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(database, headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    Ok(ActiveAccount {
        user_id: session.user.id,
        device_id: session.device_id,
        role: session.user.role,
        desktop_authorized: session.desktop_authorized,
    })
}

pub(crate) fn idempotency_key(headers: &HeaderMap) -> Option<Uuid> {
    let mut keys = headers.get_all("idempotency-key").iter();
    let key = keys.next()?.to_str().ok()?.parse().ok()?;
    keys.next().is_none().then_some(key)
}

fn bearer_token(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (scheme, token) = values.next()?.to_str().ok()?.split_once(' ')?;
    (values.next().is_none() && scheme.eq_ignore_ascii_case("Bearer") && valid_token(token))
        .then_some(token)
}

pub(crate) async fn require_admin<'e>(
    database: impl SqliteExecutor<'e>,
    headers: &HeaderMap,
) -> Result<(String, String), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(database, headers, now).await?;
    if !session.is_desktop_admin() {
        return Err(AuthFailure::Forbidden);
    }
    Ok((session.user.id, session.device_id))
}

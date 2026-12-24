//! Desktop capability is issued by the server, anchored in a pre-mobile session
//! or a local operator's one-time enrollment. Client platform/UUID are labels,
//! not authentication. A copied desktop secret is equivalent to desktop access.
use std::{io, net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::Deserialize;
use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    login::{fresh_token, local_peer, token_hash, valid_token, AuthFailure, AuthState, Device},
    normalize_username, now_ms,
    session::authenticate,
    User,
};

const CODE_TTL_MS: i64 = 10 * 60 * 1000;

/// The server operator must already have local access to the database. There
/// is intentionally no anonymous HTTP endpoint that issues enrollment codes.
pub async fn issue_desktop_enrollment(
    database: &SqlitePool,
    username: &str,
) -> io::Result<Zeroizing<String>> {
    let (_, key) =
        normalize_username(username).ok_or_else(|| io::Error::other("Invalid username"))?;
    let code = fresh_token().map_err(|_| io::Error::other("Could not generate enrollment code"))?;
    let now = now_ms().ok_or_else(|| io::Error::other("Could not read system clock"))?;
    let mut tx = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(io::Error::other)?;
    let user: User = sqlx::query_as("SELECT id,username,role,status,version FROM users WHERE username_key=? AND status='active'")
        .bind(key).fetch_optional(&mut *tx).await.map_err(io::Error::other)?.ok_or_else(|| io::Error::other("Active account not found"))?;
    sqlx::query("INSERT INTO desktop_enrollments (user_id,code_hash,user_version,expires_at) VALUES (?,?,?,?) ON CONFLICT(user_id) DO UPDATE SET code_hash=excluded.code_hash,user_version=excluded.user_version,expires_at=excluded.expires_at")
        .bind(&user.id).bind(token_hash(&code)).bind(user.version).bind(now+CODE_TTL_MS).execute(&mut *tx).await.map_err(io::Error::other)?;
    sqlx::query("INSERT INTO audit_log (id,actor_id,action,target_kind,target_id,request_id,outcome,created_at) VALUES (?,NULL,'issue_desktop_enrollment','user',?,?,'success',?)")
        .bind(Uuid::new_v4().to_string()).bind(&user.id).bind(Uuid::new_v4().to_string()).bind(now).execute(&mut *tx).await.map_err(io::Error::other)?;
    tx.commit().await.map_err(io::Error::other)?;
    Ok(code)
}

pub(super) enum LoginGrant {
    Personal,
    Trusted,
    Enroll(Vec<u8>),
}

impl LoginGrant {
    pub(super) fn authorized(&self) -> bool {
        !matches!(self, Self::Personal)
    }

    pub(super) async fn save(
        self,
        connection: &mut SqliteConnection,
        device_id: Uuid,
        now: i64,
    ) -> Result<(), AuthFailure> {
        if let Self::Enroll(proof_hash) = self {
            save_key(connection, &device_id.to_string(), &proof_hash, now).await?;
        }
        Ok(())
    }
}

pub(super) async fn login_grant(
    connection: &mut SqliteConnection,
    user: &User,
    device: &Device,
    proof: Option<&str>,
    enrollment: Option<&str>,
    now: i64,
) -> Result<LoginGrant, AuthFailure> {
    if !device.is_windows() {
        if proof.is_some() || enrollment.is_some() {
            return Err(AuthFailure::Forbidden);
        }
        return Ok(LoginGrant::Personal);
    }
    let hash = match proof {
        Some(value) if valid_token(value) => Some(token_hash(value)),
        Some(_) => return Err(AuthFailure::Validation),
        None => None,
    };
    if let Some(code) = enrollment {
        let hash = hash.ok_or(AuthFailure::Validation)?;
        consume_code(connection, user, code, now).await?;
        return Ok(LoginGrant::Enroll(hash));
    }
    let id = device.id.to_string();
    let existing: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT proof_hash FROM desktop_device_keys WHERE device_id=?")
            .bind(&id)
            .fetch_optional(&mut *connection)
            .await?;
    if let Some(expected) = existing {
        return if hash.as_ref() == Some(&expected) {
            Ok(LoginGrant::Trusted)
        } else {
            Err(AuthFailure::Forbidden)
        };
    }
    // Prevent an untrusted login with a guessed public UUID from invalidating
    // a live legacy trusted session before the existing desktop enrolls a key.
    let live_trusted: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM sessions WHERE user_id=? AND device_id=? AND desktop_authorized=1 AND revoked_at IS NULL AND expires_at>?)")
        .bind(&user.id).bind(id).bind(now).fetch_one(connection).await?;
    if live_trusted {
        return Err(AuthFailure::Forbidden);
    }
    Ok(LoginGrant::Personal)
}

async fn consume_code(
    connection: &mut SqliteConnection,
    user: &User,
    code: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    if user.status != "active" || !valid_token(code) {
        return Err(AuthFailure::Forbidden);
    }
    let used = sqlx::query("DELETE FROM desktop_enrollments WHERE user_id=? AND code_hash=? AND user_version=? AND expires_at>?")
        .bind(&user.id).bind(token_hash(code)).bind(user.version).bind(now).execute(connection).await?;
    if used.rows_affected() != 1 {
        return Err(AuthFailure::Forbidden);
    }
    Ok(())
}

async fn save_key(
    connection: &mut SqliteConnection,
    id: &str,
    hash: &[u8],
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query("INSERT INTO desktop_device_keys (device_id,proof_hash,enrolled_at) VALUES (?,?,?) ON CONFLICT(device_id) DO UPDATE SET proof_hash=excluded.proof_hash,enrolled_at=excluded.enrolled_at")
        .bind(id).bind(hash).bind(now).execute(&mut *connection).await?;
    sqlx::query("INSERT INTO audit_log (id,actor_id,action,target_kind,target_id,request_id,outcome,created_at) SELECT ?,user_id,'enroll_desktop_device','device',id,?,'success',? FROM devices WHERE id=?")
        .bind(Uuid::new_v4().to_string()).bind(Uuid::new_v4().to_string()).bind(now).bind(id).execute(connection).await?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Enrollment {
    proof: String,
}

pub(super) async fn enroll(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<Enrollment>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let proof = Zeroizing::new(input.proof);
    if !valid_token(&proof) {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" || !session.desktop_authorized {
        return Err(AuthFailure::Forbidden);
    }
    let windows: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM devices WHERE id=? AND platform='windows')",
    )
    .bind(&session.device_id)
    .fetch_one(&mut *tx)
    .await?;
    if !windows {
        return Err(AuthFailure::Forbidden);
    }
    let hash = token_hash(&proof);
    let existing: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT proof_hash FROM desktop_device_keys WHERE device_id=?")
            .bind(&session.device_id)
            .fetch_optional(&mut *tx)
            .await?;
    // An already-trusted session may install its first key. Never elevate a
    // personal bearer token in place; a recovery/enrollment code is accepted
    // only during a fresh password login that issues fresh credentials.
    if let Some(expected) = existing {
        if expected != hash {
            return Err(AuthFailure::Forbidden);
        }
    } else {
        save_key(&mut tx, &session.device_id, &hash, now).await?;
    }
    tx.commit().await?;
    Ok((
        StatusCode::NO_CONTENT,
        [(header::CACHE_CONTROL, "no-store")],
    )
        .into_response())
}

pub(super) async fn status(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&state.database, &headers, now).await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(serde_json::json!({"desktop_authorized":session.desktop_authorized})),
    )
        .into_response())
}

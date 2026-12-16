//! Administrative account deletion: preview, explicit validation and commit.
use std::{net::SocketAddr, sync::Arc};

use argon2::{
    password_hash::{phc::PasswordHash, PasswordVerifier},
    Argon2,
};
use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, Path, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use serde::Deserialize;
use serde_json::{json, Value};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::AdminState;
use crate::auth::{
    authenticate, idempotency_key, iso_time, local_peer, now_ms, valid_password, AuthFailure,
    Session, User,
};
use crate::operations::{audit, digest_of, replay_guard, respond, save_receipt};

const PLAN_TTL_MS: i64 = 5 * 60 * 1000;

#[derive(sqlx::FromRow)]
struct Plan {
    target_id: String,
    target_version: i64,
    expires_at: i64,
    validated_at: Option<i64>,
    validated_actor_version: Option<i64>,
    validated_session_id: Option<String>,
    counts: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Confirmation {
    confirmation: String,
    password: String,
}

async fn admin_session(
    transaction: &mut Transaction<'_, Sqlite>,
    headers: &HeaderMap,
) -> Result<Session, AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let session = authenticate(&mut **transaction, headers, now).await?;
    if session.user.role != "admin" || session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    Ok(session)
}

fn validated(plan: &Plan, session: &Session) -> bool {
    plan.validated_at.is_some()
        && plan.validated_actor_version == Some(session.user.version)
        && plan.validated_session_id.as_deref() == Some(session.session_id.as_str())
}

async fn target(
    transaction: &mut Transaction<'_, Sqlite>,
    user_id: &str,
) -> Result<User, AuthFailure> {
    let user: User =
        sqlx::query_as("SELECT id, username, role, status, version FROM users WHERE id = ?")
            .bind(user_id)
            .fetch_optional(&mut **transaction)
            .await?
            .ok_or(AuthFailure::UserNotFound)?;
    if user.role == "admin" && user.status == "active" {
        let other: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users
             WHERE role = 'admin' AND status = 'active' AND id != ?)",
        )
        .bind(user_id)
        .fetch_one(&mut **transaction)
        .await?;
        if !other {
            return Err(AuthFailure::LastAdminProtected);
        }
    }
    Ok(user)
}

fn request_key(headers: &HeaderMap) -> Result<String, AuthFailure> {
    Ok(idempotency_key(headers)
        .ok_or(AuthFailure::Validation)?
        .to_string())
}

async fn load_plan(
    transaction: &mut Transaction<'_, Sqlite>,
    actor: &str,
    device: &str,
    request_id: &str,
) -> Result<Option<Plan>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT target_id, target_version, expires_at, validated_at, validated_actor_version, validated_session_id, counts
         FROM account_deletion_plans WHERE actor_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(actor)
    .bind(device)
    .bind(request_id)
    .fetch_optional(&mut **transaction)
    .await?)
}

fn check_plan(plan: &Plan, user: &User, now: i64) -> Result<(), AuthFailure> {
    if plan.target_id != user.id {
        return Err(AuthFailure::Conflict);
    }
    if plan.expires_at <= now {
        return Err(AuthFailure::DeletePlanExpired);
    }
    if plan.target_version != user.version {
        return Err(AuthFailure::SyncConflict);
    }
    Ok(())
}

fn confirmation(user_id: &str) -> String {
    format!("DELETE {user_id}")
}

async fn counts(
    transaction: &mut Transaction<'_, Sqlite>,
    user_id: &str,
) -> Result<String, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT json_object(
            'preferences', (SELECT count(*) FROM preferences WHERE user_id = ?1),
            'devices', (SELECT count(*) FROM devices WHERE user_id = ?1),
            'sessions', (SELECT count(*) FROM sessions WHERE user_id = ?1),
            'playlists', (SELECT count(*) FROM playlists WHERE user_id = ?1),
            'playlist_items', (SELECT count(*) FROM playlist_items WHERE user_id = ?1),
            'likes', (SELECT count(*) FROM likes WHERE user_id = ?1),
            'saved_albums', (SELECT count(*) FROM saved_albums WHERE user_id = ?1),
            'followed_artists', (SELECT count(*) FROM followed_artists WHERE user_id = ?1),
            'listening_events', (SELECT count(*) FROM listening_events WHERE user_id = ?1),
            'playback_attempts', (SELECT count(*) FROM playback_attempts WHERE user_id = ?1),
            'recommendation_runs', (SELECT count(*) FROM recommendation_runs WHERE user_id = ?1),
            'radio_stations', (SELECT count(*) FROM radio_stations WHERE user_id = ?1),
            'recommendation_streams', (SELECT count(*) FROM recommendation_streams WHERE user_id = ?1),
            'sync_snapshots', (SELECT count(*) FROM sync_snapshots WHERE user_id = ?1),
            'import_previews', (SELECT count(*) FROM import_previews WHERE user_id = ?1)
        )",
    )
    .bind(user_id)
    .fetch_one(&mut **transaction)
    .await?)
}

pub(super) async fn preview(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let session = admin_session(&mut transaction, &headers).await?;
    let (actor, device) = (session.user.id.clone(), session.device_id.clone());
    let request_id = request_key(&headers)?;
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let user = target(&mut transaction, &user_id).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;

    // Never reuse a key already consumed by a completed admin operation.
    let used: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM admin_action_receipts
         WHERE actor_id = ? AND device_id = ? AND request_id = ?)",
    )
    .bind(&actor)
    .bind(&device)
    .bind(&request_id)
    .fetch_one(&mut *transaction)
    .await?;
    if used {
        return Err(AuthFailure::Conflict);
    }

    let plan = match load_plan(&mut transaction, &actor, &device, &request_id).await? {
        Some(plan) => {
            check_plan(&plan, &user, now)?;
            plan
        }
        None => {
            sqlx::query("DELETE FROM account_deletion_plans WHERE expires_at <= ?")
                .bind(now)
                .execute(&mut *transaction)
                .await?;
            let counts = counts(&mut transaction, &user_id).await?;
            sqlx::query_as(
                "INSERT INTO account_deletion_plans
                 (actor_id, device_id, request_id, target_id, target_version, expires_at, counts)
                 VALUES (?, ?, ?, ?, ?, ?, ?)
                 RETURNING target_id, target_version, expires_at, validated_at, validated_actor_version, validated_session_id, counts",
            )
            .bind(&actor)
            .bind(&device)
            .bind(&request_id)
            .bind(&user_id)
            .bind(user.version)
            .bind(now + PLAN_TTL_MS)
            .bind(counts)
            .fetch_one(&mut *transaction)
            .await?
        }
    };
    let counts: Value = serde_json::from_str(&plan.counts).map_err(|_| AuthFailure::Unavailable)?;
    let body = json!({
        "plan_id": request_id,
        "user_id": user_id,
        "version": plan.target_version,
        "expires_at": iso_time(plan.expires_at)?,
        "confirmation": confirmation(&user_id),
        "counts": counts,
        "validated": validated(&plan, &session),
    });
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(body)))
}

pub(super) async fn validate(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<Confirmation>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    let source = local_peer(source)?;
    let mut transaction = state.database.begin().await?;
    let session = admin_session(&mut transaction, &headers).await?;
    let (actor, device) = (session.user.id.clone(), session.device_id.clone());
    let request_id = request_key(&headers)?;
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let password = Zeroizing::new(input.password);
    let user_id = user_id.to_string();
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let user = target(&mut transaction, &user_id).await?;
    let plan = load_plan(&mut transaction, &actor, &device, &request_id)
        .await?
        .ok_or(AuthFailure::DeletePlanNotFound)?;
    check_plan(&plan, &user, now)?;
    if input.confirmation != confirmation(&user_id) || !valid_password(&password) {
        return Err(AuthFailure::Validation);
    }
    let (username_key, hash): (String, String) =
        sqlx::query_as("SELECT username_key, password_hash FROM users WHERE id = ?")
            .bind(&actor)
            .fetch_one(&mut *transaction)
            .await?;
    transaction.commit().await?;

    // Use the login throttling and Argon2 concurrency limit. Never hold a
    // SQLite write lock while verifying a password.
    state
        .password_checks
        .record_attempt(source, &username_key)?;
    let permit = state.password_checks.reserve_password_check()?;
    let verified = tokio::task::spawn_blocking(move || {
        let _permit = permit;
        PasswordHash::new(&hash).is_ok_and(|hash| {
            Argon2::default()
                .verify_password(password.as_bytes(), &hash)
                .is_ok()
        })
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)?;
    if !verified {
        return Err(AuthFailure::Credentials);
    }

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let current = admin_session(&mut transaction, &headers).await?;
    if current.session_id != session.session_id || current.user.version != session.user.version {
        return Err(AuthFailure::Expired);
    }
    let user = target(&mut transaction, &user_id).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let plan = load_plan(&mut transaction, &actor, &device, &request_id)
        .await?
        .ok_or(AuthFailure::DeletePlanNotFound)?;
    check_plan(&plan, &user, now)?;
    sqlx::query(
        "UPDATE account_deletion_plans
         SET validated_at = ?, validated_actor_version = ?, validated_session_id = ?
         WHERE actor_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(now)
    .bind(current.user.version)
    .bind(&current.session_id)
    .bind(&actor)
    .bind(&device)
    .bind(&request_id)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::NO_CONTENT, None))
}

pub(super) async fn commit(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let session = admin_session(&mut transaction, &headers).await?;
    let (actor, device) = (session.user.id.clone(), session.device_id.clone());
    let request_id = request_key(&headers)?;
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let body = Value::Null;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    // Replay must precede target lookup: after commit the account is gone.
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "delete",
        &user_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }

    let user = target(&mut transaction, &user_id).await?;
    let plan = load_plan(&mut transaction, &actor, &device, &request_id)
        .await?
        .ok_or(AuthFailure::DeletePlanNotFound)?;
    check_plan(&plan, &user, now)?;
    if !validated(&plan, &session) {
        return Err(AuthFailure::DeletePlanNotValidated);
    }

    sqlx::query("INSERT INTO user_deletions (user_id, actor_id, deleted_at) VALUES (?, ?, ?)")
        .bind(&user_id)
        .bind(&actor)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
    // Record the real acting admin; purge will anonymize the actor if it is
    // the account being removed (including older audit events).
    audit(
        &mut transaction,
        &actor,
        "delete_user",
        "user",
        &user_id,
        &request_id,
        now,
    )
    .await?;
    super::deletion_data::purge(&mut transaction, &user_id).await?;

    // Self-deletion is allowed only if another active admin remains. In that
    // case no receipt can be attached to the now-removed device, and a replay
    // necessarily returns ACCOUNT_DELETED instead of authorizing a request.
    if actor != user_id {
        let digest = digest_of("delete", &user_id, &body)?;
        save_receipt(
            &state.receipt_cipher,
            &mut transaction,
            &actor,
            &device,
            &request_id,
            "delete",
            &user_id,
            &digest,
            &body,
            StatusCode::NO_CONTENT,
            now,
        )
        .await?;
    }
    transaction.commit().await?;
    Ok(respond(StatusCode::NO_CONTENT, None))
}

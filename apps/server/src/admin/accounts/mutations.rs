use super::*;

pub(in super::super) async fn create_user(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<NewAccount>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let (username, username_key) =
        normalize_username(&input.username).ok_or(AuthFailure::Validation)?;
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;
    let digest = digest_of("create", "", &body)?;

    // Gate expensive hashing behind the authenticated role check, then repeat
    // the check inside the write transaction as the authoritative one.
    require_admin(&state.database, &headers).await?;
    let temporary = fresh_token()?;
    let password_hash = hash_password(&state, &temporary).await?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "create",
        "",
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }

    let user: Option<User> = sqlx::query_as(
        "INSERT INTO users (id, username, username_key, password_hash, role, status, version, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, 'must_change_password', 1, ?6, ?6)
         ON CONFLICT(username_key) DO NOTHING
         RETURNING id, username, role, status, version",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(username)
    .bind(username_key)
    .bind(&password_hash)
    .bind(input.role.as_str())
    .bind(now)
    .fetch_optional(&mut *transaction)
    .await?;
    let user = user.ok_or(AuthFailure::UsernameTaken)?;
    create_preferences(&mut *transaction, &user.id)
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    let response = json!({ "user": user, "temporary_password": &*temporary });
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "create",
        &user.id,
        &digest,
        &response,
        StatusCode::CREATED,
        now,
    )
    .await?;
    audit(
        &mut transaction,
        &actor,
        "create_user",
        "user",
        &user.id,
        &request_id,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::CREATED, Some(response)))
}

pub(in super::super) async fn update_user(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<AccountUpdate>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;
    let digest = digest_of("update", &user_id, &body)?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "update",
        &user_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }

    let current: Option<User> = load_user(&mut *transaction, &user_id).await?;
    let current = current.ok_or(AuthFailure::UserNotFound)?;
    if input.version != current.version {
        return Err(AuthFailure::SyncConflict);
    }
    if matches!(input.status, Some(AccountStatus::Active))
        && current.status == "must_change_password"
    {
        // Only the owner's password change lifts the forced-rotation status.
        return Err(AuthFailure::Validation);
    }
    let new_role = input
        .role
        .map_or_else(|| current.role.clone(), |role| role.as_str().to_owned());
    let new_status = input.status.map_or_else(
        || current.status.clone(),
        |status| status.as_str().to_owned(),
    );

    if current.role == "admin"
        && current.status == "active"
        && (new_role != "admin" || new_status != "active")
    {
        let other: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users WHERE role = 'admin' AND status = 'active' AND id != ?)",
        )
        .bind(&user_id)
        .fetch_one(&mut *transaction)
        .await?;
        if !other {
            return Err(AuthFailure::LastAdminProtected);
        }
    }

    let user = if new_role == current.role && new_status == current.status {
        current
    } else {
        let updated = sqlx::query(
            "UPDATE users SET role = ?1, status = ?2, version = version + 1, updated_at = ?3
             WHERE id = ?4 AND version = ?5",
        )
        .bind(new_role)
        .bind(&new_status)
        .bind(now)
        .bind(&user_id)
        .bind(input.version)
        .execute(&mut *transaction)
        .await?;
        // A concurrent change moved the row between the read and the write.
        if updated.rows_affected() == 0 {
            return Err(AuthFailure::SyncConflict);
        }
        if new_status == "blocked" {
            sqlx::query(
                "UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL",
            )
            .bind(now)
            .bind(&user_id)
            .execute(&mut *transaction)
            .await?;
        }
        audit(
            &mut transaction,
            &actor,
            "update_user",
            "user",
            &user_id,
            &request_id,
            now,
        )
        .await?;
        load_user(&mut *transaction, &user_id)
            .await?
            .ok_or(AuthFailure::UserNotFound)?
    };
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "update",
        &user_id,
        &digest,
        &json!(user),
        StatusCode::OK,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!(user))))
}

pub(in super::super) async fn reset_password(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let body = Value::Null;
    let digest = digest_of("reset", &user_id, &body)?;

    require_admin(&state.database, &headers).await?;
    // A blocked account stays blocked: reset only replaces the secret and
    // revokes the sessions, so check existence but not the status here.
    if load_user(&state.database, &user_id).await?.is_none() {
        return Err(AuthFailure::UserNotFound);
    }
    let temporary = fresh_token()?;
    let password_hash = hash_password(&state, &temporary).await?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "reset",
        &user_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }
    load_user(&mut *transaction, &user_id)
        .await?
        .ok_or(AuthFailure::UserNotFound)?;

    sqlx::query(
        "UPDATE users SET password_hash = ?1,
                status = CASE WHEN status = 'blocked' THEN 'blocked' ELSE 'must_change_password' END,
                version = version + 1, updated_at = ?2
         WHERE id = ?3",
    )
    .bind(&password_hash)
    .bind(now)
    .bind(&user_id)
    .execute(&mut *transaction)
    .await?;
    sqlx::query("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND revoked_at IS NULL")
        .bind(now)
        .bind(&user_id)
        .execute(&mut *transaction)
        .await?;
    let user = load_user(&mut *transaction, &user_id)
        .await?
        .ok_or(AuthFailure::UserNotFound)?;
    let response = json!({ "user": user, "temporary_password": &*temporary });
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "reset",
        &user_id,
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    audit(
        &mut transaction,
        &actor,
        "reset_password",
        "user",
        &user_id,
        &request_id,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}

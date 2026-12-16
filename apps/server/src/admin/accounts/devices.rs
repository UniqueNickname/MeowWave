use super::*;

pub(in super::super) async fn list_devices(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(user_id) = path.map_err(|_| AuthFailure::Validation)?;
    let (limit, cursor) = parse_page(query)?;
    let user_id = user_id.to_string();
    let mut transaction = state.database.begin().await?;
    let (actor, _) = require_admin(&mut *transaction, &headers).await?;
    if load_user(&mut *transaction, &user_id).await?.is_none() {
        return Err(AuthFailure::UserNotFound);
    }
    let context = actor.as_bytes();
    let after = match decode_cursor(&state.admin_devices_cursor, cursor, context).await? {
        Value::Null => String::new(),
        Value::String(id) => id,
        _ => return Err(AuthFailure::Validation),
    };
    let mut rows: Vec<DeviceRow> = sqlx::query_as(
        "SELECT id, name, platform, last_seen, revoked_at
         FROM devices WHERE user_id = ? AND id > ? ORDER BY id LIMIT ?",
    )
    .bind(&user_id)
    .bind(after)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &state.admin_devices_cursor,
            &Value::String(last.id.clone()),
            context,
        )?))
    } else {
        None
    };
    let items: Vec<Value> = rows
        .into_iter()
        .map(|row| {
            let mut device = json!({
                "id": row.id,
                "name": row.name,
                "platform": row.platform,
                "last_seen_at": iso_time(row.last_seen)?,
            });
            if let Some(revoked_at) = row.revoked_at {
                device["revoked_at"] = Value::String(iso_time(revoked_at)?);
            }
            Ok(device)
        })
        .collect::<Result<_, AuthFailure>>()?;
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(cursor) = next_cursor {
        body["next_cursor"] = Value::String(cursor);
    }
    Ok(respond(StatusCode::OK, Some(body)))
}

pub(in super::super) async fn revoke_device(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, Uuid)>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path((user_id, device_id)) = path.map_err(|_| AuthFailure::Validation)?;
    let user_id = user_id.to_string();
    let device_id = device_id.to_string();
    let body = Value::Null;
    let digest = digest_of("revoke_device", &device_id, &body)?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "revoke_device",
        &device_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value.filter(|value| !value.is_null())));
    }
    if load_user(&mut *transaction, &user_id).await?.is_none() {
        return Err(AuthFailure::UserNotFound);
    }
    let revoked: Option<Option<i64>> =
        sqlx::query_scalar("SELECT revoked_at FROM devices WHERE user_id = ? AND id = ?")
            .bind(&user_id)
            .bind(&device_id)
            .fetch_optional(&mut *transaction)
            .await?;
    if revoked.ok_or(AuthFailure::DeviceNotFound)?.is_none() {
        sqlx::query("UPDATE devices SET revoked_at = ? WHERE user_id = ? AND id = ?")
            .bind(now)
            .bind(&user_id)
            .bind(&device_id)
            .execute(&mut *transaction)
            .await?;
        sqlx::query("UPDATE sessions SET revoked_at = ? WHERE user_id = ? AND device_id = ? AND revoked_at IS NULL")
            .bind(now)
            .bind(&user_id)
            .bind(&device_id)
            .execute(&mut *transaction)
            .await?;
        audit(
            &mut transaction,
            &actor,
            "revoke_device",
            "device",
            &device_id,
            &request_id,
            now,
        )
        .await?;
    }
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "revoke_device",
        &device_id,
        &digest,
        &Value::Null,
        StatusCode::NO_CONTENT,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::NO_CONTENT, None))
}

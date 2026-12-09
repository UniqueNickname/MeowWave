use super::*;

fn hhmm(value: &str) -> bool {
    let bytes = value.as_bytes();
    let [h1, h2, b':', m1, m2] = *bytes else {
        return false;
    };
    if ![h1, h2, m1, m2].iter().all(u8::is_ascii_digit) {
        return false;
    }
    let hours = (h1 - b'0') * 10 + (h2 - b'0');
    let minutes = (m1 - b'0') * 10 + (m2 - b'0');
    hours <= 23 && minutes <= 59
}

// Храним строку IANA-имени без проверки по базе часовых поясов, но не
// допускаем произвольный текст в конфигурации.
fn timezone(value: &str) -> bool {
    (1..=64).contains(&value.len())
        && value.starts_with(|c: char| c.is_ascii_alphabetic())
        && value
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'/' | b'-' | b'+'))
}

fn schedule_json(row: ScheduleRow) -> Value {
    json!({
        "timezone": row.timezone,
        "daily_local_time": row.daily_local_time,
        "backup_local_time": row.backup_local_time,
        "version": row.version,
    })
}

pub(in super::super) async fn get_schedule(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut transaction = state.database.begin().await?;
    require_admin(&mut *transaction, &headers).await?;
    let row: Option<ScheduleRow> = sqlx::query_as(
        "SELECT timezone, daily_local_time, backup_local_time, version FROM schedule_config WHERE id = 1",
    )
    .fetch_optional(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let row = row.ok_or(AuthFailure::Unavailable)?;
    Ok(respond(StatusCode::OK, Some(schedule_json(row))))
}

pub(in super::super) async fn update_schedule(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AuthState>>,
    headers: HeaderMap,
    input: Result<Json<ScheduleInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !timezone(&input.timezone)
        || !hhmm(&input.daily_local_time)
        || !hhmm(&input.backup_local_time)
    {
        return Err(AuthFailure::Validation);
    }
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    let digest = digest_of("schedule_update", "global", &body)?;
    if let Some((status, value)) = replay_guard(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "schedule_update",
        "global",
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value));
    }

    // version — оптимистичная блокировка одиночной строки расписания.
    let updated: Option<ScheduleRow> = sqlx::query_as(
        "UPDATE schedule_config SET timezone = ?1, daily_local_time = ?2,
           backup_local_time = ?3, version = version + 1, updated_at = ?4
         WHERE id = 1 AND version = ?5
         RETURNING timezone, daily_local_time, backup_local_time, version",
    )
    .bind(&input.timezone)
    .bind(&input.daily_local_time)
    .bind(&input.backup_local_time)
    .bind(now)
    .bind(input.version)
    .fetch_optional(&mut *transaction)
    .await?;
    let row = updated.ok_or(AuthFailure::SyncConflict)?;
    audit(
        &mut transaction,
        &actor,
        "update_schedule",
        "schedule",
        "global",
        &request_id,
        now,
    )
    .await?;
    let response = schedule_json(row);
    save_receipt(
        &state,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "schedule_update",
        "global",
        &digest,
        &response,
        StatusCode::OK,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::OK, Some(response)))
}

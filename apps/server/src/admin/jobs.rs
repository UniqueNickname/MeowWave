// Админский контур планировщика: список фоновых задач, ручной запуск генераций,
// повтор задачи и редактирование расписания. Ответы повторяются по
// Idempotency-Key через запечатанные квитанции, каждое изменение пишет audit.

use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sqlx::FromRow;
use uuid::Uuid;

use super::AdminState;
use crate::auth::{
    idempotency_key, iso_time, local_peer, now_ms, require_admin, seal, AuthFailure,
};
use crate::operations::{audit, decode_cursor, digest_of, replay_guard, respond, save_receipt};
use crate::recommendations::current_slots;

const JOB_STATUSES: [&str; 6] = [
    "queued",
    "running",
    "retry",
    "succeeded",
    "failed",
    "superseded",
];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct JobsQuery {
    limit: Option<u16>,
    cursor: Option<String>,
    status: Option<String>,
}

#[derive(Deserialize, Serialize, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub(super) enum JobKind {
    DailyMix,
    WeeklyReleases,
    RadioSeeds,
    RadioSnapshots,
    Thematic,
    Acoustic,
    Discovery,
    Forgotten,
    ListeningAggregate,
    TasteRefresh,
}

impl JobKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::DailyMix => "daily_mix",
            Self::WeeklyReleases => "weekly_releases",
            Self::RadioSeeds => "radio_seeds",
            Self::RadioSnapshots => "radio_snapshots",
            Self::Thematic => "thematic",
            Self::Acoustic => "acoustic",
            Self::Discovery => "discovery",
            Self::Forgotten => "forgotten",
            Self::ListeningAggregate => "listening_aggregate",
            Self::TasteRefresh => "taste_refresh",
        }
    }

    // Планировщик ведёт эти виды по пользователю; агрегаты слушания — глобальные.
    fn per_user(self) -> bool {
        !matches!(self, Self::ListeningAggregate)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum RadioMode {
    Due,
    ForceAll,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct JobInput {
    kind: JobKind,
    user_id: Option<Uuid>,
    #[serde(skip_serializing_if = "Option::is_none")]
    radio_mode: Option<RadioMode>,
    #[serde(skip_serializing_if = "Option::is_none")]
    station_id: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ScheduleInput {
    timezone: String,
    daily_local_time: String,
    backup_local_time: String,
    version: i64,
}

#[derive(FromRow)]
struct ScheduleRow {
    timezone: String,
    daily_local_time: String,
    backup_local_time: String,
    version: i64,
}

#[derive(FromRow)]
struct JobRow {
    id: String,
    kind: String,
    scope: String,
    slot: String,
    status: String,
    attempt: i64,
    last_started_at: Option<i64>,
    succeeded_at: Option<i64>,
    next_attempt_at: i64,
    error_code: Option<String>,
}

const JOB_COLUMNS: &str = "id, kind, scope, slot, status, attempt, last_started_at, succeeded_at, \
     next_attempt_at, error_code";

fn job_json(row: JobRow) -> Result<Value, AuthFailure> {
    let mut value = json!({
        "id": row.id,
        "kind": row.kind,
        "scope": row.scope,
        "slot": row.slot,
        "status": row.status,
        "attempt": row.attempt,
        "next_attempt_at": iso_time(row.next_attempt_at)?,
    });
    if let Some(started) = row.last_started_at {
        value["last_started_at"] = Value::String(iso_time(started)?);
    }
    if let Some(succeeded) = row.succeeded_at {
        value["succeeded_at"] = Value::String(iso_time(succeeded)?);
    }
    if let Some(code) = row.error_code {
        value["error_code"] = Value::String(code);
    }
    Ok(value)
}

// Общий рендер задачи по id для других админских контуров (commit restore).
pub(crate) async fn job_json_by_id(
    database: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    job_id: &str,
) -> Result<Option<Value>, AuthFailure> {
    let row: Option<JobRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {cols} FROM jobs WHERE id = ?1",
        cols = JOB_COLUMNS
    )))
    .bind(job_id)
    .fetch_optional(&mut **database)
    .await?;
    row.map(job_json).transpose()
}

fn parse_jobs_query(
    query: Result<Query<JobsQuery>, QueryRejection>,
) -> Result<(u16, Option<String>, Option<String>), AuthFailure> {
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    if let Some(status) = &query.status {
        if !JOB_STATUSES.contains(&status.as_str()) {
            return Err(AuthFailure::Validation);
        }
    }
    Ok((limit, query.cursor, query.status))
}

// Формат HH:MM ровно из двух пар цифр — так же, как CHECK в schedule_config.
pub(super) async fn list_jobs(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    query: Result<Query<JobsQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let (limit, cursor, status) = parse_jobs_query(query)?;
    let mut transaction = state.database.begin().await?;
    let (actor, _) = require_admin(&mut *transaction, &headers).await?;
    let context = actor.as_bytes();
    let (after_time, after_id) =
        match decode_cursor(&state.admin_jobs_cursor, cursor, context).await? {
            Value::Null => (0, String::new()),
            Value::Array(pair) => match pair.as_slice() {
                [Value::Number(time), Value::String(id)] => {
                    (time.as_i64().ok_or(AuthFailure::Validation)?, id.clone())
                }
                _ => return Err(AuthFailure::Validation),
            },
            _ => return Err(AuthFailure::Validation),
        };
    let mut rows: Vec<JobRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {cols} FROM jobs
         WHERE (next_attempt_at > ?1 OR (next_attempt_at = ?1 AND id > ?2))
           AND (?3 IS NULL OR status = ?3)
         ORDER BY next_attempt_at, id LIMIT ?4",
        cols = JOB_COLUMNS
    )))
    .bind(after_time)
    .bind(&after_id)
    .bind(&status)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &state.admin_jobs_cursor,
            &json!([last.next_attempt_at, last.id.clone()]),
            context,
        )?))
    } else {
        None
    };
    let items: Vec<Value> = rows.into_iter().map(job_json).collect::<Result<_, _>>()?;
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(cursor) = next_cursor {
        body["next_cursor"] = Value::String(cursor);
    }
    Ok(respond(StatusCode::OK, Some(body)))
}

pub(super) async fn create_job(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<JobInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let body = serde_json::to_value(&input).map_err(|_| AuthFailure::Unavailable)?;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;

    // Естественный ключ (kind, scope, slot) выбирается до квитанции, чтобы
    // повтор с тем же ключом возвращал идентичный ответ.
    let scope = if input.kind.per_user() {
        let Some(user_id) = input.user_id else {
            return Err(AuthFailure::Validation);
        };
        let active: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM users WHERE id = ? AND status = 'active')",
        )
        .bind(user_id.to_string())
        .fetch_one(&mut *transaction)
        .await?;
        if !active {
            return Err(AuthFailure::Validation);
        }
        user_id.to_string()
    } else {
        if input.user_id.is_some() {
            return Err(AuthFailure::Validation);
        }
        "global".to_owned()
    };
    if !matches!(input.kind, JobKind::RadioSnapshots)
        && (input.radio_mode.is_some() || input.station_id.is_some())
        || input.radio_mode.is_some() && input.station_id.is_some()
    {
        return Err(AuthFailure::Validation);
    }
    let slots = current_slots(&mut transaction, now).await?;
    let slot = match input.kind {
        JobKind::RadioSnapshots => match input.station_id {
            Some(station) => {
                let valid: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM radio_stations WHERE id=? AND user_id=?)",
                )
                .bind(station.to_string())
                .bind(&scope)
                .fetch_one(&mut *transaction)
                .await?;
                if !valid {
                    return Err(AuthFailure::RecommendationNotFound);
                }
                format!("single/{station}")
            }
            None if matches!(input.radio_mode, Some(RadioMode::ForceAll)) => "force/all".into(),
            None => "due/all".into(),
        },
        JobKind::TasteRefresh => "current".to_owned(),
        JobKind::WeeklyReleases => slots.weekly,
        JobKind::Thematic => slots.thematic,
        JobKind::Acoustic => slots.acoustic,
        JobKind::Discovery => slots.discovery,
        JobKind::Forgotten => slots.forgotten,
        _ => slots.daily,
    };
    let target = format!("{}:{scope}:{slot}", input.kind.as_str());
    let digest = digest_of("job_create", &target, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "job_create",
        &target,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value));
    }

    let row: JobRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO jobs (id,kind,scope,slot,status,scheduled_at,next_attempt_at,
                           generation_revision,manual_priority,enqueued_at)
         VALUES (?1,?2,?3,?4,'queued',?5,?5,
            1+coalesce((SELECT max(generation_revision) FROM recommendation_runs
                        WHERE user_id=?3 AND kind=?2 AND slot=?4),0),1,?5)
         ON CONFLICT(kind,scope,slot) DO UPDATE SET {update} RETURNING {cols}",
        update = manual_retry_set("excluded.scheduled_at"),
        cols = JOB_COLUMNS
    )))
    .bind(Uuid::new_v4().to_string())
    .bind(input.kind.as_str())
    .bind(&scope)
    .bind(&slot)
    .bind(now)
    .fetch_one(&mut *transaction)
    .await?;
    audit(
        &mut transaction,
        &actor,
        "enqueue_job",
        "job",
        &target,
        &request_id,
        now,
    )
    .await?;
    let response = job_json(row)?;
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "job_create",
        &target,
        &digest,
        &response,
        StatusCode::ACCEPTED,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::ACCEPTED, Some(response)))
}

pub(super) async fn retry_job(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Path(job_id) = path.map_err(|_| AuthFailure::Validation)?;
    let compact_job_id = job_id.simple().to_string();
    let job_id = job_id.to_string();
    let body = Value::Null;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    let digest = digest_of("job_retry", &job_id, &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "job_retry",
        &job_id,
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value));
    }

    let row: Option<JobRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "UPDATE jobs SET {update}
         WHERE id=(SELECT id FROM jobs WHERE id IN (?1,?3) ORDER BY (id=?1) DESC LIMIT 1)
         RETURNING {cols}",
        update = manual_retry_set("?2"),
        cols = JOB_COLUMNS
    )))
    .bind(&job_id)
    .bind(now)
    .bind(&compact_job_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let row = row.ok_or(AuthFailure::JobNotFound)?;
    audit(
        &mut transaction,
        &actor,
        "retry_job",
        "job",
        &job_id,
        &request_id,
        now,
    )
    .await?;
    let response = job_json(row)?;
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        "job_retry",
        &job_id,
        &digest,
        &response,
        StatusCode::ACCEPTED,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::ACCEPTED, Some(response)))
}

mod schedule;
pub(super) use schedule::{get_schedule, update_schedule};

// For recommendation jobs, an accepted manual request leaves live work alone.
// A pending rerun becomes the next revision in the same fenced commit.
fn manual_retry_set(now: &str) -> String {
    let live = format!(
        "jobs.kind IN ('daily_mix','weekly_releases','thematic','acoustic','discovery','forgotten','radio_seeds','radio_recording','radio_artist','radio_snapshots')
         AND jobs.status='running' AND jobs.lease_until>{now}"
    );
    let set =
        |name, next: &str| format!("{name}=CASE WHEN {live} THEN jobs.{name} ELSE {next} END");
    let revision = "CASE WHEN jobs.kind='radio_snapshots' THEN jobs.generation_revision+1 ELSE
        max(jobs.generation_revision,1+coalesce((
        SELECT max(r.generation_revision) FROM recommendation_runs r
        WHERE r.user_id=jobs.scope AND r.kind=CASE
           WHEN jobs.kind IN ('radio_recording','radio_artist') THEN 'radio_seeds' ELSE jobs.kind END
        AND r.slot=CASE jobs.kind WHEN 'radio_recording' THEN jobs.slot||'/recording'
          WHEN 'radio_artist' THEN jobs.slot||'/artist' ELSE jobs.slot END),0)) END";
    [
        format!("pending_rerun=CASE WHEN {live} THEN 1 ELSE 0 END"),
        set("status", "'queued'"),
        set("fence", "jobs.fence+1"),
        set("attempt", "0"),
        set("generation_revision", revision),
        set("scheduled_at", now),
        set("next_attempt_at", now),
        set("enqueued_at", now),
        set("manual_priority", "1"),
        set("lease_until", "NULL"),
        set("error_code", "NULL"),
        set("finished_at", "NULL"),
        set(
            "details",
            "CASE WHEN jobs.kind='radio_snapshots' THEN NULL ELSE jobs.details END",
        ),
    ]
    .join(", ")
}

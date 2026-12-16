// Админский контур бэкапов (ADMIN.md): очередь согласованных снимков БД,
// preview-план восстановления с TTL и подтверждение, ставящее в очередь
// задачу db_restore. Файлы снимков живут в серверном корне рядом с БД,
// имя файла выводится из id и в API не публикуется; абсолютные пути и
// произвольные файлы API не принимает. Физическое восстановление выполняет
// модуль restore при запуске сервера (см. restore.rs) — это окно maintenance.

use std::{fs, net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{sqlite::SqliteConnectOptions, Connection, FromRow, SqliteConnection};
use uuid::Uuid;

use super::BackupState;
use crate::auth::{
    idempotency_key, iso_time, local_peer, now_ms, require_admin, seal, AuthFailure,
};
use crate::operations::{audit, decode_cursor, digest_of, replay_guard, respond, save_receipt};

use crate::scheduler::{BACKUP_JOB_KIND, RESTORE_JOB_KIND};

// У preview-плана ограниченный срок: подтверждение связывается с проверкой,
// выполненной недавно (ADMIN.md: у каждого preview TTL, параметры и срок).
const PLAN_TTL_MS: i64 = 15 * 60 * 1000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct BackupsQuery {
    limit: Option<u16>,
    cursor: Option<String>,
}

#[derive(FromRow)]
struct BackupRow {
    id: String,
    created_at: i64,
    state: String,
    size_bytes: Option<i64>,
    sha256: Option<String>,
    schema_version: i64,
}

#[derive(FromRow)]
struct PlanRow {
    id: String,
    backup_id: String,
    expires_at: i64,
    schema_version: i64,
    summary: String,
    committed_at: Option<i64>,
    job_id: Option<String>,
}

const BACKUP_COLUMNS: &str = "id, created_at, state, size_bytes, sha256, schema_version";

// Имя файла снимка выводится из id; путь для API не значим и не показывается.
fn backup_filename(backup_id: &str) -> String {
    format!("{backup_id}.sqlite")
}

// Серверный корень снимков: каталог backups рядом с файлом основной БД.
fn backups_dir(database_file: &str) -> Option<std::path::PathBuf> {
    std::path::Path::new(database_file)
        .parent()
        .map(|parent| parent.join("backups"))
}

fn backup_json(row: BackupRow) -> Result<Value, AuthFailure> {
    let mut value = json!({
        "id": row.id,
        "created_at": iso_time(row.created_at)?,
        "state": row.state,
        "schema_version": row.schema_version,
    });
    if let Some(size) = row.size_bytes {
        value["size_bytes"] = json!(size);
    }
    if let Some(sha256) = row.sha256 {
        value["sha256"] = Value::String(sha256);
    }
    Ok(value)
}

fn plan_json(row: PlanRow) -> Result<Value, AuthFailure> {
    Ok(json!({
        "id": row.id,
        "backup_id": row.backup_id,
        "expires_at": iso_time(row.expires_at)?,
        "schema_version": row.schema_version,
        "summary": row.summary,
    }))
}

async fn load_backup(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    backup_id: &str,
) -> Result<BackupRow, AuthFailure> {
    let row: Option<BackupRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {cols} FROM backups WHERE id = ?1",
        cols = BACKUP_COLUMNS
    )))
    .bind(backup_id)
    .fetch_optional(&mut **transaction)
    .await?;
    row.ok_or(AuthFailure::BackupNotFound)
}

// Читает файл только что созданного снимка: digest и размер нужны, чтобы
// план восстановления сверял файл, а не только строку в БД.
fn hash_backup(path: &std::path::Path) -> Result<(i64, String), AuthFailure> {
    let bytes = fs::read(path).map_err(|_| AuthFailure::BackupNotRestorable)?;
    let digest = Sha256::digest(&bytes);
    let size = i64::try_from(bytes.len()).map_err(|_| AuthFailure::Unavailable)?;
    Ok((
        size,
        digest.iter().fold(String::new(), |mut acc, byte| {
            acc.push_str(&format!("{byte:02x}"));
            acc
        }),
    ))
}

// Открывает файл снимка отдельно от пула основной БД и проверяет его так же,
// как исполнитель проверяет свой результат: quick_check, foreign_key_check
// и версия схемы внутри самого файла.
async fn inspect_backup(path: &std::path::Path) -> Result<(i64, Vec<String>), AuthFailure> {
    let options = SqliteConnectOptions::new()
        .filename(path)
        .create_if_missing(false)
        .read_only(true);
    let mut connection = SqliteConnection::connect_with(&options)
        .await
        .map_err(|_| AuthFailure::BackupNotRestorable)?;
    let checks: Vec<String> = sqlx::query_scalar("PRAGMA quick_check")
        .fetch_all(&mut connection)
        .await
        .map_err(|_| AuthFailure::BackupNotRestorable)?;
    if checks.len() != 1 || checks[0] != "ok" {
        return Err(AuthFailure::BackupNotRestorable);
    }
    let violations: i64 = sqlx::query_scalar("SELECT count(*) FROM pragma_foreign_key_check")
        .fetch_one(&mut connection)
        .await
        .map_err(|_| AuthFailure::BackupNotRestorable)?;
    if violations != 0 {
        return Err(AuthFailure::BackupNotRestorable);
    }
    let schema_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&mut connection)
        .await
        .map_err(|_| AuthFailure::BackupNotRestorable)?;
    let mut summary_parts = Vec::new();
    for table in ["users", "devices", "audit_log", "jobs"] {
        let count: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("SELECT count(*) FROM {table}")))
                .fetch_one(&mut connection)
                .await
                .map_err(|_| AuthFailure::BackupNotRestorable)?;
        summary_parts.push(format!("{table}={count}"));
    }
    Ok((schema_version, summary_parts))
}

pub(super) async fn list_backups(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<BackupState>>,
    headers: HeaderMap,
    query: Result<Query<BackupsQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = state.database.begin().await?;
    let (actor, _) = require_admin(&mut *transaction, &headers).await?;
    let context = actor.as_bytes();
    let (after_time, after_id) =
        match decode_cursor(&state.admin_backups_cursor, query.cursor, context).await? {
            Value::Null => (i64::MAX, String::new()),
            Value::Array(pair) => match pair.as_slice() {
                [Value::Number(time), Value::String(id)] => {
                    (time.as_i64().ok_or(AuthFailure::Validation)?, id.clone())
                }
                _ => return Err(AuthFailure::Validation),
            },
            _ => return Err(AuthFailure::Validation),
        };
    let mut rows: Vec<BackupRow> = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "SELECT {cols} FROM backups
         WHERE (created_at < ?1 OR (created_at = ?1 AND id < ?2))
         ORDER BY created_at DESC, id DESC LIMIT ?3",
        cols = BACKUP_COLUMNS
    )))
    .bind(after_time)
    .bind(&after_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &state.admin_backups_cursor,
            &json!([last.created_at, last.id.clone()]),
            context,
        )?))
    } else {
        None
    };
    let items: Vec<Value> = rows
        .into_iter()
        .map(backup_json)
        .collect::<Result<_, _>>()?;
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(cursor) = next_cursor {
        body["next_cursor"] = Value::String(cursor);
    }
    Ok(respond(StatusCode::OK, Some(body)))
}

// POST без тела — каждое новое намерение создаёт отдельный снимок;
// повтор того же Idempotency-Key возвращает запечатанный ответ.
pub(super) async fn create_backup(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<BackupState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let body = Value::Null;

    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (actor, device) = require_admin(&mut *transaction, &headers).await?;
    let digest = digest_of(BACKUP_JOB_KIND, "global", &body)?;
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        BACKUP_JOB_KIND,
        "global",
        &body,
        now,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(respond(status, value));
    }

    let schema_version: i64 = sqlx::query_scalar("SELECT max(version) FROM _sqlx_migrations")
        .fetch_one(&mut *transaction)
        .await?;
    let backup_id = Uuid::new_v4().to_string();
    let row: BackupRow = sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "INSERT INTO backups (id, created_at, state, schema_version, filename)
         VALUES (?1, ?2, 'queued', ?3, ?4)
         RETURNING {cols}",
        cols = BACKUP_COLUMNS
    )))
    .bind(&backup_id)
    .bind(now)
    .bind(schema_version)
    .bind(backup_filename(&backup_id))
    .fetch_one(&mut *transaction)
    .await?;
    // Снимок создаёт исполнитель через очередь jobs: одна задача на снимок.
    sqlx::query(
        "INSERT INTO jobs (id, kind, scope, slot, status, scheduled_at, next_attempt_at)
         VALUES (?1, ?2, 'global', ?3, 'queued', ?4, ?4)",
    )
    .bind(Uuid::new_v4().to_string())
    .bind(BACKUP_JOB_KIND)
    .bind(&backup_id)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    audit(
        &mut transaction,
        &actor,
        "create_backup",
        "backup",
        &backup_id,
        &request_id,
        now,
    )
    .await?;
    let response = backup_json(row)?;
    save_receipt(
        &state.receipt_cipher,
        &mut transaction,
        &actor,
        &device,
        &request_id,
        BACKUP_JOB_KIND,
        "global",
        &digest,
        &response,
        StatusCode::ACCEPTED,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(respond(StatusCode::ACCEPTED, Some(response)))
}

mod restore_plans;
pub(super) use restore_plans::{commit_restore, create_restore_plan};

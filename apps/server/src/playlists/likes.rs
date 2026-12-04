use super::*;
use crate::{auth::iso_time, catalog::resolve_track};
use serde_json::{json, Value};

#[derive(sqlx::FromRow)]
struct LikeRow {
    entity_id: String,
    active: bool,
    version: i64,
    changed_at: i64,
}

impl LikeRow {
    fn body(&self) -> Result<Value, AuthFailure> {
        Ok(json!({
            "entity_id": self.entity_id, "active": self.active,
            "version": self.version, "changed_at": iso_time(self.changed_at)?,
        }))
    }
}

pub(super) async fn list(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) || query.cursor.as_ref().is_some_and(|c| c.len() > 4096) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = library.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = format!("likes/{}", account.user_id);
    let (before, before_id): (i64, String) = if let Some(cursor) = query.cursor {
        let bytes = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| AuthFailure::Validation)?;
        let value = open_sealed(&library.cursor, &bytes, context.as_bytes())
            .map_err(|_| AuthFailure::Validation)?;
        serde_json::from_value(value).map_err(|_| AuthFailure::Validation)?
    } else {
        (i64::MAX, String::new())
    };
    let mut rows: Vec<LikeRow> = sqlx::query_as(
        "SELECT entity_id, active, version, changed_at FROM likes WHERE user_id = ? AND active = 1
         AND (changed_at, entity_id) < (?, ?) ORDER BY changed_at DESC, entity_id DESC LIMIT ?",
    )
    .bind(account.user_id)
    .bind(before)
    .bind(before_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let items = rows
        .iter()
        .map(LikeRow::body)
        .collect::<Result<Vec<_>, _>>()?;
    let mut page = json!({"items":items, "has_more":has_more});
    if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        let tail = json!([last.changed_at, last.entity_id]);
        page["next_cursor"] =
            json!(URL_SAFE_NO_PAD.encode(seal(&library.cursor, &tail, context.as_bytes())?));
    }
    Ok(response(StatusCode::OK, page))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SetSaved {
    active: bool,
    base_version: i64,
}

pub(super) async fn set(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<SetSaved>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(recording) = path.map_err(|_| AuthFailure::Validation)?;
    let recording = recording.to_string();
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.base_version < 0 {
        return Err(AuthFailure::Validation);
    }
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = library.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM like_receipts
         WHERE user_id = ? AND device_id = ? AND recording_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&recording)
    .bind(&request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some((saved, body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        let body: Value = serde_json::from_str(&body).map_err(|_| AuthFailure::Unavailable)?;
        transaction.commit().await?;
        return Ok(response(StatusCode::OK, body));
    }
    let canonical = resolve_track(&mut transaction, &recording)
        .await?
        .ok_or(AuthFailure::TrackNotFound)?
        .id
        .to_string();
    let current: Option<LikeRow> = sqlx::query_as(
        "SELECT entity_id, active, version, changed_at FROM likes WHERE user_id = ? AND entity_id = ?",
    ).bind(&account.user_id).bind(&canonical).fetch_optional(&mut *transaction).await?;
    let version = current.as_ref().map_or(0, |row| row.version);
    let body = if let Some(row) = current.as_ref().filter(|row| row.active == input.active) {
        row.body()?
    } else if input.base_version != version {
        let current = current
            .as_ref()
            .map(LikeRow::body)
            .transpose()?
            .unwrap_or_else(|| json!({"entity_id":canonical,"active":false,"version":0}));
        return Ok(response(
            StatusCode::CONFLICT,
            json!({
                "code":"SYNC_CONFLICT", "request_id":Uuid::new_v4(), "retryable":false,
                "params":{"current":current},
            }),
        ));
    } else {
        let row = LikeRow {
            entity_id: canonical,
            active: input.active,
            version: version.checked_add(1).ok_or(AuthFailure::Unavailable)?,
            changed_at: now_ms().ok_or(AuthFailure::Unavailable)?,
        };
        let body = row.body()?;
        sqlx::query("INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (user_id, entity_id) DO UPDATE SET active = excluded.active,
                     version = excluded.version, changed_at = excluded.changed_at")
            .bind(&account.user_id).bind(&row.entity_id).bind(row.active).bind(row.version).bind(row.changed_at)
            .execute(&mut *transaction).await?;
        sqlx::query("INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
                     VALUES (?, 'personal', 'like', ?, ?, ?, 'upsert', ?)")
            .bind(&account.user_id).bind(&row.entity_id).bind(row.version).bind(body.to_string()).bind(row.changed_at)
            .execute(&mut *transaction).await?;
        body
    };
    sqlx::query(
        "INSERT INTO like_receipts (user_id, device_id, recording_id, request_id, digest, response)
                 VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(account.user_id)
    .bind(account.device_id)
    .bind(recording)
    .bind(request_id)
    .bind(digest.as_slice())
    .bind(body.to_string())
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, body))
}

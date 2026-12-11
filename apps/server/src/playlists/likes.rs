use super::*;
use crate::{
    auth::{iso_time, ActiveAccount},
    catalog::resolve_track,
};
use serde_json::json;

#[derive(sqlx::FromRow)]
struct LikeRow {
    entity_id: String,
    active: bool,
    version: i64,
    changed_at: i64,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct LikeState {
    pub(crate) entity_id: String,
    active: bool,
    pub(crate) version: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    changed_at: Option<String>,
}

pub(crate) async fn snapshot_likes(
    database: &mut SqliteConnection,
    user: &str,
    limit: i64,
) -> Result<Vec<LikeState>, AuthFailure> {
    sqlx::query_as::<_, LikeRow>(
        "SELECT entity_id, active, version, changed_at FROM likes WHERE user_id = ?
         ORDER BY entity_id LIMIT ?",
    )
    .bind(user)
    .bind(limit)
    .fetch_all(database)
    .await?
    .into_iter()
    .map(LikeState::try_from)
    .collect()
}

impl TryFrom<LikeRow> for LikeState {
    type Error = AuthFailure;

    fn try_from(row: LikeRow) -> Result<Self, AuthFailure> {
        Ok(Self {
            entity_id: row.entity_id,
            active: row.active,
            version: row.version,
            changed_at: Some(iso_time(row.changed_at)?),
        })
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
    let tail = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        let tail = json!([last.changed_at, last.entity_id]);
        Some(URL_SAFE_NO_PAD.encode(seal(&library.cursor, &tail, context.as_bytes())?))
    } else {
        None
    };
    let items = rows
        .into_iter()
        .map(LikeState::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let mut page = json!({"items":items, "has_more":has_more});
    if let Some(cursor) = tail {
        page["next_cursor"] = json!(cursor);
    }
    Ok(response(StatusCode::OK, page))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SetSaved {
    pub(crate) active: bool,
    pub(crate) base_version: i64,
}

pub(crate) enum LikeOutcome {
    Applied(LikeState),
    Duplicate(LikeState),
    Conflict(LikeState),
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
    let mut transaction = library.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let result = apply_like(&mut transaction, &account, &recording, &request_id, input).await?;
    transaction.commit().await?;
    match result {
        LikeOutcome::Applied(body) | LikeOutcome::Duplicate(body) => {
            Ok(response(StatusCode::OK, body))
        }
        LikeOutcome::Conflict(current) => Ok(response(
            StatusCode::CONFLICT,
            json!({
                "code":"SYNC_CONFLICT", "request_id":Uuid::new_v4(), "retryable":false,
                "params":{"current":current},
            }),
        )),
    }
}

pub(crate) async fn apply_like(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
    request_id: &str,
    input: SetSaved,
) -> Result<LikeOutcome, AuthFailure> {
    if input.base_version < 0 {
        return Err(AuthFailure::Validation);
    }
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM like_receipts
         WHERE user_id = ? AND device_id = ? AND recording_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(recording)
    .bind(request_id)
    .fetch_optional(&mut *database)
    .await?;
    if let Some((saved, body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        return serde_json::from_str(&body)
            .map(LikeOutcome::Duplicate)
            .map_err(|_| AuthFailure::Unavailable);
    }
    let canonical = resolve_track(database, recording)
        .await?
        .ok_or(AuthFailure::TrackNotFound)?
        .id
        .to_string();
    let current: Option<LikeRow> = sqlx::query_as(
        "SELECT entity_id, active, version, changed_at FROM likes WHERE user_id = ? AND entity_id = ?",
    ).bind(&account.user_id).bind(&canonical).fetch_optional(&mut *database).await?;
    let version = current.as_ref().map_or(0, |row| row.version);
    let (state, changed) = match current {
        Some(row) if row.active == input.active => (LikeState::try_from(row)?, false),
        current if input.base_version != version => {
            return Ok(LikeOutcome::Conflict(match current {
                Some(row) => LikeState::try_from(row)?,
                None => LikeState {
                    entity_id: canonical,
                    active: false,
                    version: 0,
                    changed_at: None,
                },
            }));
        }
        _ => {
            let row = LikeRow {
                entity_id: canonical,
                active: input.active,
                version: version.checked_add(1).ok_or(AuthFailure::Unavailable)?,
                changed_at: now_ms().ok_or(AuthFailure::Unavailable)?,
            };
            sqlx::query("INSERT INTO likes (user_id, entity_id, active, version, changed_at) VALUES (?, ?, ?, ?, ?)
                     ON CONFLICT (user_id, entity_id) DO UPDATE SET active = excluded.active,
                     version = excluded.version, changed_at = excluded.changed_at")
            .bind(&account.user_id).bind(&row.entity_id).bind(row.active).bind(row.version).bind(row.changed_at)
            .execute(&mut *database).await?;
            let changed_at = row.changed_at;
            let state = LikeState::try_from(row)?;
            sqlx::query("INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
                     VALUES (?, 'personal', 'like', ?, ?, ?, 'upsert', ?)")
            .bind(&account.user_id).bind(&state.entity_id).bind(state.version)
            .bind(serde_json::to_string(&state).map_err(|_| AuthFailure::Unavailable)?).bind(changed_at)
            .execute(&mut *database).await?;
            (state, true)
        }
    };
    sqlx::query(
        "INSERT INTO like_receipts (user_id, device_id, recording_id, request_id, digest, response)
                 VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(recording)
    .bind(request_id)
    .bind(digest.as_slice())
    .bind(serde_json::to_string(&state).map_err(|_| AuthFailure::Unavailable)?)
    .execute(database)
    .await?;
    Ok(if changed {
        LikeOutcome::Applied(state)
    } else {
        LikeOutcome::Duplicate(state)
    })
}

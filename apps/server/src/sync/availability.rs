use serde_json::json;

use super::*;
use crate::auth::{iso_time, now_ms, ActiveAccount};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Report {
    state: FileState,
}

#[derive(Deserialize)]
#[serde(rename_all = "lowercase")]
enum FileState {
    Available,
    Missing,
    Removed,
}

#[derive(sqlx::FromRow)]
struct Row {
    device_id: String,
    recording_id: String,
    state: String,
    version: i64,
    checked_at: i64,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Availability {
    device_id: String,
    pub(super) recording_id: String,
    state: String,
    updated_at: String,
}

impl Row {
    fn availability(self) -> Result<Availability, AuthFailure> {
        Ok(Availability {
            device_id: self.device_id,
            recording_id: self.recording_id,
            state: self.state,
            updated_at: iso_time(self.checked_at)?,
        })
    }
}

pub(super) async fn snapshot_rows(
    database: &mut SqliteConnection,
    user: &str,
    limit: i64,
) -> Result<Vec<(i64, Availability)>, AuthFailure> {
    sqlx::query_as::<_, Row>(
        "SELECT device_id, recording_id, state, version, checked_at
         FROM device_availability WHERE user_id = ? ORDER BY device_id, recording_id LIMIT ?",
    )
    .bind(user)
    .bind(limit)
    .fetch_all(database)
    .await?
    .into_iter()
    .map(|row| Ok((row.version, row.availability()?)))
    .collect()
}

pub(super) async fn list(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit()?;
    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = format!("availability/{}", account.user_id);
    let (device, recording): (String, String) = query
        .cursor
        .as_deref()
        .map(|cursor| sync.decode(cursor, context.as_bytes()))
        .transpose()?
        .unwrap_or_default();
    let mut rows: Vec<Row> = sqlx::query_as(
        "SELECT device_id, recording_id, state, version, checked_at
         FROM device_availability WHERE user_id = ? AND (device_id, recording_id) > (?, ?)
         ORDER BY device_id, recording_id LIMIT ?",
    )
    .bind(account.user_id)
    .bind(device)
    .bind(recording)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(sync.encode((&last.device_id, &last.recording_id), context.as_bytes())?)
    } else {
        None
    };
    let items = rows
        .into_iter()
        .map(Row::availability)
        .collect::<Result<Vec<_>, _>>()?;
    let mut page = json!({"items":items, "has_more":has_more});
    if let Some(cursor) = next_cursor {
        page["next_cursor"] = json!(cursor);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}

pub(super) enum Outcome {
    Applied(i64, Availability),
    Duplicate(i64, Availability),
    Conflict(i64, Option<Availability>),
}

pub(super) async fn apply(
    database: &mut SqliteConnection,
    account: &ActiveAccount,
    recording: &str,
    base_version: i64,
    report: Report,
) -> Result<Outcome, AuthFailure> {
    if base_version < 0 {
        return Err(AuthFailure::Validation);
    }
    let exists: bool = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM recordings WHERE id = ?)")
        .bind(recording)
        .fetch_one(&mut *database)
        .await?;
    if !exists {
        return Err(AuthFailure::TrackNotFound);
    }
    let state = match report.state {
        FileState::Available => "available",
        FileState::Missing => "missing",
        FileState::Removed => "removed",
    };
    let previous: Option<Row> = sqlx::query_as(
        "SELECT device_id, recording_id, state, version, checked_at
         FROM device_availability WHERE user_id = ? AND device_id = ? AND recording_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(recording)
    .fetch_optional(&mut *database)
    .await?;
    let version = previous.as_ref().map_or(0, |row| row.version);
    match previous {
        Some(row) if row.state == state => {
            return Ok(Outcome::Duplicate(version, row.availability()?));
        }
        previous if version != base_version => {
            return Ok(Outcome::Conflict(
                version,
                previous.map(Row::availability).transpose()?,
            ));
        }
        _ => {}
    }
    let version = version.checked_add(1).ok_or(AuthFailure::Unavailable)?;
    let checked_at = now_ms().ok_or(AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO device_availability (user_id, device_id, recording_id, state, version, checked_at)
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT (device_id, recording_id)
         DO UPDATE SET state = excluded.state, version = excluded.version, checked_at = excluded.checked_at",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(recording)
    .bind(state)
    .bind(version)
    .bind(checked_at)
    .execute(&mut *database)
    .await?;
    let availability = Availability {
        device_id: account.device_id.clone(),
        recording_id: recording.to_owned(),
        state: state.to_owned(),
        updated_at: iso_time(checked_at)?,
    };
    sqlx::query(
        "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
         VALUES (?, 'personal', 'availability', ?, ?, ?, 'upsert', ?)",
    )
    .bind(&account.user_id)
    .bind(recording)
    .bind(version)
    .bind(serde_json::to_string(&availability).map_err(|_| AuthFailure::Unavailable)?)
    .bind(checked_at)
    .execute(&mut *database)
    .await?;
    Ok(Outcome::Applied(version, availability))
}

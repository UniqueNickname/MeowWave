use serde_json::json;

use super::Context;
use crate::{auth::iso_time, sync::*};

#[derive(sqlx::FromRow)]
struct Attempt {
    attempt_id: String,
    device_id: String,
    recording_id: String,
    started_at: i64,
    ended_at: Option<i64>,
    listened_ms: i64,
    unique_ms: i64,
    coverage: Option<f64>,
    qualified: bool,
    quick_skip: bool,
    full: bool,
    context: String,
}

impl Attempt {
    fn response(self) -> Result<Value, AuthFailure> {
        let context: Context =
            serde_json::from_str(&self.context).map_err(|_| AuthFailure::Unavailable)?;
        let mut body = json!({
            "id":self.attempt_id, "device_id":self.device_id, "recording_id":self.recording_id,
            "started_at":iso_time(self.started_at)?, "listened_ms":self.listened_ms, "unique_ms":self.unique_ms,
            "coverage":self.coverage, "qualified":self.qualified, "quick_skip":self.quick_skip,
            "full":self.full, "context":context
        });
        if let Some(ended_at) = self.ended_at {
            body["ended_at"] = json!(iso_time(ended_at)?);
        }
        Ok(body)
    }
}

pub(in crate::sync) async fn list_history(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = usize::from(query.limit()?);
    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let (epoch, revision): (String, i64) = sqlx::query_as(
        "SELECT epoch, coalesce((SELECT revision FROM listening_history_revisions WHERE user_id = ?), 0)
         FROM sync_state WHERE singleton = 1",
    )
    .bind(&account.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    let scope = format!("listening/history/{}/{epoch}/{revision}", account.user_id);
    let (started_at, device, attempt): (i64, String, String) = query
        .cursor
        .as_deref()
        .map(|cursor| sync.decode(cursor, scope.as_bytes()))
        .transpose()?
        // RFC 3339 attempt timestamps are always below this exclusive upper bound.
        .unwrap_or_else(|| (i64::MAX, String::new(), String::new()));
    let mut items: Vec<Attempt> = sqlx::query_as(
        "SELECT attempt_id, device_id, recording_id, started_at, ended_at, listened_ms, unique_ms,
                coverage, qualified, quick_skip, full, context
         FROM playback_attempts WHERE user_id = ? AND (started_at, device_id, attempt_id) < (?, ?, ?)
         ORDER BY started_at DESC, device_id DESC, attempt_id DESC LIMIT ?",
    )
    .bind(account.user_id)
    .bind(started_at)
    .bind(device)
    .bind(attempt)
    .bind(limit as i64 + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = if has_more {
        let last = items.last().ok_or(AuthFailure::Unavailable)?;
        Some(sync.encode(
            (last.started_at, &last.device_id, &last.attempt_id),
            scope.as_bytes(),
        )?)
    } else {
        None
    };
    let items = items
        .into_iter()
        .map(Attempt::response)
        .collect::<Result<Vec<_>, _>>()?;
    let mut page = json!({"items":items, "has_more":has_more});
    if let Some(cursor) = next_cursor {
        page["next_cursor"] = json!(cursor);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}

use serde_json::json;
use uuid::Uuid;

use crate::{auth::iso_time, sync::*};

use super::collection_history::{collection_page, CollectionView};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::sync) struct RecentQuery {
    cursor: Option<String>,
    limit: Option<u16>,
    view: Option<CollectionView>,
}

#[derive(sqlx::FromRow)]
struct RecentEntity {
    kind: String,
    entity_id: Option<String>,
    last_played_at: i64,
}

pub(in crate::sync) async fn list_recent(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    query: Result<Query<RecentQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = usize::from(page_limit(query.limit, query.cursor.as_deref())?);
    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let (epoch, revision): (String, i64) = sqlx::query_as(
        "SELECT epoch, coalesce((SELECT revision FROM listening_history_revisions WHERE user_id = ?), 0)
         FROM sync_state WHERE singleton = 1",
    )
    .bind(&account.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    let scope = format!("listening/recent/{}/{epoch}/{revision}", account.user_id);
    if let Some(view) = query.view {
        let response = collection_page(
            &mut transaction,
            &sync,
            &account.user_id,
            &scope,
            view,
            query.cursor.as_deref(),
            limit,
        )
        .await?;
        transaction.commit().await?;
        return Ok(response);
    }
    let (last_played_at, kind, entity): (i64, String, String) = query
        .cursor
        .as_deref()
        .map(|cursor| sync.decode(cursor, scope.as_bytes()))
        .transpose()?
        // Attempt timestamps are always below this exclusive upper bound.
        .unwrap_or_else(|| (i64::MAX, String::new(), String::new()));
    // One row per played entity: the attempt context names the entity unless the
    // context is a bare track launch, which is identified by the recording itself.
    // Wave and queue contexts have no stable entity and stay outside the contract.
    let mut items: Vec<RecentEntity> = sqlx::query_as(
        "SELECT kind, entity_id, max(started_at) AS last_played_at
         FROM (
             SELECT CASE WHEN json_extract(context, '$.kind') = 'track' THEN recording_id
                         ELSE json_extract(context, '$.id') END AS entity_id,
                    json_extract(context, '$.kind') AS kind,
                    started_at
             FROM playback_attempts
             WHERE user_id = ?
               AND json_extract(context, '$.kind') IN
                   ('track', 'album', 'playlist', 'radio', 'mix', 'weekly', 'thematic', 'acoustic', 'discovery', 'forgotten')
         )
         GROUP BY kind, entity_id
         HAVING entity_id IS NOT NULL
            AND (last_played_at, kind, entity_id) < (?, ?, ?)
         ORDER BY last_played_at DESC, kind DESC, entity_id DESC
         LIMIT ?",
    )
    .bind(&account.user_id)
    .bind(last_played_at)
    .bind(kind)
    .bind(entity)
    .bind(limit as i64 + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = items.len() > limit;
    items.truncate(limit);
    let next_cursor = if has_more {
        let last = items.last().ok_or(AuthFailure::Unavailable)?;
        Some(sync.encode(
            (
                last.last_played_at,
                &last.kind,
                last.entity_id.as_deref().unwrap_or_default(),
            ),
            scope.as_bytes(),
        )?)
    } else {
        None
    };
    let items = items
        .into_iter()
        .map(|item| -> Result<Value, AuthFailure> {
            let entity_id = item.entity_id.ok_or(AuthFailure::Unavailable)?;
            // Ingested contexts always carry UUID entity references.
            let entity_id = Uuid::parse_str(&entity_id).map_err(|_| AuthFailure::Unavailable)?;
            Ok(json!({
                "id": entity_id,
                "kind": item.kind,
                "last_played_at": iso_time(item.last_played_at)?
            }))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let mut page = json!({"items":items, "has_more":has_more});
    if let Some(cursor) = next_cursor {
        page["next_cursor"] = json!(cursor);
    }
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response())
}

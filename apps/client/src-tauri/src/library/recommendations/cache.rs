use reqwest::Url;
use serde_json::{json, Value};

use super::{AuthClient, AuthError, Session};
use crate::library::profile_db;

pub(super) async fn write_cache(
    state: &AuthClient,
    session: &Session,
    key: &str,
    payload: &Value,
) -> Result<(), AuthError> {
    let mut db = profile_db::open_offline_database(state, session).await?;
    sqlx::query(
        "INSERT INTO recommendation_cache VALUES (?, ?, CAST(unixepoch('subsec') * 1000 AS INTEGER))
         ON CONFLICT(request_key) DO UPDATE SET payload = excluded.payload, updated_at = excluded.updated_at
         WHERE coalesce(json_extract(excluded.payload, '$.snapshot_revision'),0)
           >= coalesce(json_extract(recommendation_cache.payload, '$.snapshot_revision'),0)",
    )
    .bind(key).bind(payload.to_string()).execute(&mut db).await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    sqlx::query(
        "DELETE FROM recommendation_cache WHERE request_key IN (
            SELECT request_key FROM recommendation_cache ORDER BY updated_at DESC, request_key LIMIT -1 OFFSET 128
         )",
    ).execute(&mut db).await.map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(())
}

pub(super) async fn read_cache(
    state: &AuthClient,
    session: &Session,
    key: &str,
) -> Result<Value, AuthError> {
    let mut db = profile_db::open_offline_database(state, session).await?;
    let cached: Option<String> =
        sqlx::query_scalar("SELECT payload FROM recommendation_cache WHERE request_key = ?")
            .bind(key)
            .fetch_optional(&mut db)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?;
    let mut payload: Value = serde_json::from_str(&cached.ok_or(AuthError::ServerUnreachable)?)
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    payload["cached"] = json!(true);
    if let Some(base) = radio_list_base(key) {
        let keys: std::collections::HashSet<String> = sqlx::query_scalar(
            "SELECT request_key FROM recommendation_cache
             WHERE request_key LIKE ? AND json_array_length(payload,'$.items')>0
               AND json_extract(payload,'$.snapshot_revision')>0",
        )
        .bind(format!("{base}/fixed-radio/%"))
        .fetch_all(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?
        .into_iter()
        .collect();
        if let Some(items) = payload["items"].as_array_mut() {
            for item in items {
                let Some(kind) = item["seed_kind"].as_str() else {
                    continue;
                };
                let Some(id) = item["seed_id"].as_str() else {
                    continue;
                };
                item["offline_playable"] =
                    json!(keys.contains(&format!("{base}/fixed-radio/{kind}/{id}")));
            }
        }
    }
    Ok(payload)
}

fn radio_list_base(key: &str) -> Option<Url> {
    let mut url = Url::parse(key).ok()?;
    let prefix = url.path().strip_suffix("/v1/me/recommendations/radios")?;
    let path = format!("{prefix}/v1/me/recommendations/streams");
    url.set_path(&path);
    url.set_query(None);
    Some(url)
}

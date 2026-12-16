use super::*;
use crate::auth::api;
use serde_json::json;

#[cfg(windows)]
mod convergence;

fn row(seq: u32, title: &str) -> SnapshotRow {
    let id = Uuid::new_v4();
    serde_json::from_value(json!({
        "seq": seq, "scope":"catalog", "kind":"recording", "entity_id":id,
        "version":1, "action":"upsert", "payload":{"id":id,"title":title}
    }))
    .unwrap()
}

async fn visible(cache: &mut Cache) -> (String, String) {
    sqlx::query_as("SELECT json_extract(payload, '$.title'), cursor FROM cached_entities CROSS JOIN sync_state WHERE kind = 'recording'")
        .fetch_one(&mut cache.database).await.unwrap()
}

#[path = "tests/offline_playlists.rs"]
mod offline_playlists;

#[path = "tests/replay.rs"]
mod replay;

#[path = "tests/pull.rs"]
mod pull_flow;

#[path = "tests/cache_validation.rs"]
mod cache_validation;

#[path = "tests/migrations_and_snapshots.rs"]
mod migrations_and_snapshots;

#[path = "tests/profile_scope.rs"]
mod profile_scope;

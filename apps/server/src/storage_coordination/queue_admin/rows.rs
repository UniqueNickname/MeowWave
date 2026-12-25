use serde::Serialize;

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct BatchRow {
    id: String,
    scope: String,
    created_at: i64,
    cancelled_at: Option<i64>,
    active_jobs: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct InventoryRow {
    node_id: String,
    ready: i64,
    pending: i64,
    missing: i64,
    corrupt: i64,
    ready_bytes: i64,
    cache_bytes: i64,
    cache_entries: i64,
}

#[derive(Serialize, sqlx::FromRow)]
pub(super) struct DeleteCandidate {
    node_id: String,
    object_key: String,
    size_bytes: i64,
    references: i64,
    status: String,
}

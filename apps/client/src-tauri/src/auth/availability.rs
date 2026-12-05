use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
pub(super) enum FileState {
    Available,
    Missing,
    Removed,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Report {
    pub(super) state: FileState,
}

#[cfg(windows)]
pub(super) async fn enqueue(
    database: &mut sqlx::SqliteConnection,
    device: uuid::Uuid,
    recording: uuid::Uuid,
    state: FileState,
) -> Result<(), sqlx::Error> {
    let id = format!("{device}/{recording}");
    let payload = serde_json::json!(Report { state }).to_string();
    sqlx::query(
        "WITH latest AS (
             SELECT coalesce(confirmed_revision, base_version) AS version, payload
             FROM outbox WHERE kind = 'availability' AND entity_id = ?1 ORDER BY local_seq DESC LIMIT 1
         ), cached AS (
             SELECT version, json_object('state', json_extract(payload, '$.state')) AS payload
             FROM cached_entities WHERE kind = 'availability' AND entity_id = ?1
         )
         INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
         SELECT ?2, 'availability', ?1, coalesce((SELECT version FROM latest), (SELECT version FROM cached), 0), ?3
         WHERE coalesce((SELECT payload FROM latest), (SELECT payload FROM cached), '') <> ?3",
    )
    .bind(id)
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(payload)
    .execute(database)
    .await?;
    Ok(())
}

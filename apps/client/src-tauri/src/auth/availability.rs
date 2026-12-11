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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) download: Option<DownloadObservation>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DownloadObservation {
    pub(super) provider: crate::music::MusicProvider,
    pub(super) external_key: String,
    pub(super) duration_ms: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) placement: Option<DownloadPlacement>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DownloadPlacement {
    pub(super) artist: Option<String>,
    pub(super) album: Option<String>,
    pub(super) release_date: Option<String>,
    pub(super) disc: Option<u32>,
    pub(super) track: Option<u32>,
    pub(super) artwork_url: Option<String>,
    pub(super) artist_artwork_url: Option<String>,
}

#[cfg(windows)]
pub(super) async fn enqueue(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    device: uuid::Uuid,
    recording: uuid::Uuid,
    state: FileState,
) -> Result<(), sqlx::Error> {
    enqueue_report(
        transaction,
        device,
        recording,
        Report {
            state,
            download: None,
        },
    )
    .await
}

#[cfg(windows)]
pub(super) async fn enqueue_report(
    transaction: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    device: uuid::Uuid,
    recording: uuid::Uuid,
    report: Report,
) -> Result<(), sqlx::Error> {
    let id = format!("{device}/{recording}");
    let payload = serde_json::json!(report).to_string();
    let conflict_revision: Option<i64> = sqlx::query_scalar(
        "SELECT conflict_revision FROM outbox WHERE kind = 'availability' AND entity_id = ?
         AND state = 'conflict' AND conflict_revision IS NOT NULL ORDER BY local_seq LIMIT 1",
    )
    .bind(&id)
    .fetch_optional(&mut **transaction)
    .await?;
    if conflict_revision.is_some() {
        // The conflict has prevented any newer pending reports for this file from being sent.
        sqlx::query(
            "DELETE FROM outbox WHERE kind = 'availability' AND entity_id = ? AND state IN ('conflict', 'pending')",
        )
        .bind(&id)
        .execute(&mut **transaction)
        .await?;
    }
    sqlx::query(
        "WITH latest AS (
             SELECT coalesce(confirmed_revision, base_version) AS version, payload
             FROM outbox WHERE kind = 'availability' AND entity_id = ?1 ORDER BY local_seq DESC LIMIT 1
         ), cached AS (
             SELECT version, json_object('state', json_extract(payload, '$.state')) AS payload
             FROM cached_entities WHERE kind = 'availability' AND entity_id = ?1
         )
         INSERT INTO outbox (op_id, kind, entity_id, base_version, payload)
         SELECT ?2, 'availability', ?1, coalesce(?4, (SELECT version FROM latest), (SELECT version FROM cached), 0), ?3
         WHERE ?4 IS NOT NULL OR coalesce((SELECT payload FROM latest), (SELECT payload FROM cached), '') <> ?3",
    )
    .bind(id)
    .bind(uuid::Uuid::new_v4().to_string())
    .bind(payload)
    .bind(conflict_revision)
    .execute(&mut **transaction)
    .await?;
    Ok(())
}

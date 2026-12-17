use sqlx::{sqlite::SqliteConnectOptions, Connection, SqliteConnection};
use time::format_description::well_known::Rfc3339;

use super::*;

pub(super) async fn save(target: &Target, event: &Event) -> Result<(), ()> {
    let mut payload = serde_json::to_value(event).map_err(|_| ())?;
    payload["occurred_at"] = event.wall_at.format(&Rfc3339).map_err(|_| ())?.into();
    let mut database = SqliteConnection::connect_with(
        &SqliteConnectOptions::new()
            .filename(&target.path)
            .busy_timeout(Duration::from_millis(100)),
    )
    .await
    .map_err(|_| ())?;
    let mut tx = database
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(|_| ())?;
    if let Some(source) = &target.source {
        // First audible event is also a durable observation. This recovers
        // from a transient failure to enqueue immediately after native open.
        crate::library::catalog::observations::insert(
            &mut tx,
            target.device,
            source.provider,
            &source.external_key,
            &source.title,
            event.duration_ms,
        )
        .await
        .map_err(|_| ())?;
        let canonical: Option<String> = sqlx::query_scalar(
            "SELECT recording_id FROM provider_observations
             WHERE device_id=? AND provider=? AND external_key=? AND recording_id IS NOT NULL",
        )
        .bind(target.device.to_string())
        .bind(source.provider.as_str())
        .bind(&source.external_key)
        .fetch_optional(&mut *tx)
        .await
        .map_err(|_| ())?;
        if let Some(canonical) = canonical {
            payload["recording_id"] = Uuid::parse_str(&canonical)
                .map_err(|_| ())?
                .to_string()
                .into();
        } else {
            sqlx::query(
                "INSERT INTO pending_source_events
                   (event_id,attempt_id,device_id,provider,external_key,seq,payload,wall_at)
                 VALUES (?,?,?,?,?,?,?,?) ON CONFLICT(event_id) DO NOTHING",
            )
            .bind(event.event_id.to_string())
            .bind(event.attempt_id.to_string())
            .bind(target.device.to_string())
            .bind(source.provider.as_str())
            .bind(&source.external_key)
            .bind(event.seq as i64)
            .bind(payload.to_string())
            .bind((event.wall_at.unix_timestamp_nanos() / 1_000_000) as i64)
            .execute(&mut *tx)
            .await
            .map_err(|_| ())?;
            return tx.commit().await.map_err(|_| ());
        }
    }
    sqlx::query(
        "INSERT INTO playback_journal (event_id, attempt_id, device_id, seq, payload, wall_at)
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(event_id) DO NOTHING",
    )
    .bind(event.event_id.to_string())
    .bind(event.attempt_id.to_string())
    .bind(target.device.to_string())
    .bind(event.seq as i64)
    .bind(payload.to_string())
    .bind((event.wall_at.unix_timestamp_nanos() / 1_000_000) as i64)
    .execute(&mut *tx)
    .await
    .map_err(|_| ())?;
    tx.commit().await.map_err(|_| ())
}

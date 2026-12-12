use super::queue::{radio_batch, RadioBatch};
use crate::auth::AuthFailure;
use crate::recommendations::config::RADIO_START;
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::SeedKind;
use sqlx::SqliteConnection;
use std::collections::HashSet;

pub(crate) async fn rebuild_daily_carousels(
    transaction: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let start = crate::recommendations::current_slots(transaction, now)
        .await?
        .daily_started_at;
    let stale: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, seed_kind, seed_id FROM radio_stations
         WHERE user_id = ? AND source = 'daily'
           AND (carousel_updated_at IS NULL OR carousel_updated_at < ?)
         ORDER BY seed_kind, seed_id",
    )
    .bind(user)
    .bind(start)
    .fetch_all(&mut *transaction)
    .await?;
    if stale.is_empty() {
        return Ok(());
    }
    let seen = HashSet::new();
    for (station_id, seed_kind, seed_id) in stale {
        let items = radio_batch(
            transaction,
            RadioBatch {
                user,
                device: None,
                kind: SeedKind::from_storage(&seed_kind),
                seed: &seed_id,
                seen: &seen,
                opening: true,
                limit: RADIO_START,
                now,
            },
        )
        .await?;
        sqlx::query("DELETE FROM radio_station_items WHERE station_id = ?")
            .bind(&station_id)
            .execute(&mut *transaction)
            .await?;
        for (position, item) in items.iter().enumerate() {
            sqlx::query(
                "INSERT INTO radio_station_items (station_id, position, recording_id) VALUES (?, ?, ?)",
            )
            .bind(&station_id)
            .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
            .bind(&item.id)
            .execute(&mut *transaction)
            .await?;
        }
        sqlx::query("UPDATE radio_stations SET carousel_updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(&station_id)
            .execute(&mut *transaction)
            .await?;
        record_issuances(
            transaction,
            user,
            "radio",
            &items
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            now,
        )
        .await?;
    }
    Ok(())
}

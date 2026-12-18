use super::queue::{radio_batch, RadioBatch};
use crate::auth::AuthFailure;
use crate::recommendations::config::RADIO_START;
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::models::SeedKind;
use sqlx::SqliteConnection;
use std::collections::HashSet;

pub(super) struct PreparedCarousel {
    seed_kind: String,
    seed_id: String,
    items: Vec<String>,
}

/// Select carousel items before any station writes, within the same deferred snapshot.
pub(super) async fn prepare_daily_carousels(
    db: &mut SqliteConnection,
    user: &str,
    wanted: &HashSet<(String, String)>,
    now: i64,
) -> Result<Vec<PreparedCarousel>, AuthFailure> {
    let start = crate::recommendations::current_slots(db, now)
        .await?
        .daily_started_at;
    let mut seeds: Vec<_> = wanted.iter().collect();
    seeds.sort_unstable();
    let mut prepared = Vec::new();
    let seen = HashSet::new();
    for (seed_kind, seed_id) in seeds {
        let station: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT source, carousel_updated_at FROM radio_stations
             WHERE user_id=? AND seed_kind=? AND seed_id=?",
        )
        .bind(user)
        .bind(seed_kind)
        .bind(seed_id)
        .fetch_optional(&mut *db)
        .await?;
        if station.is_some_and(|(source, updated)| {
            source != "daily" || updated.is_some_and(|at| at >= start)
        }) {
            continue;
        }
        let items = radio_batch(
            db,
            RadioBatch {
                user,
                device: None,
                kind: SeedKind::from_storage(seed_kind),
                seed: seed_id,
                seen: &seen,
                opening: true,
                limit: RADIO_START,
                now,
            },
        )
        .await?
        .into_iter()
        .map(|track| track.id)
        .collect();
        prepared.push(PreparedCarousel {
            seed_kind: seed_kind.clone(),
            seed_id: seed_id.clone(),
            items,
        });
    }
    Ok(prepared)
}

pub(super) async fn publish_daily_carousels(
    db: &mut SqliteConnection,
    user: &str,
    now: i64,
    prepared: Vec<PreparedCarousel>,
) -> Result<(), AuthFailure> {
    for PreparedCarousel {
        seed_kind,
        seed_id,
        items,
    } in prepared
    {
        let station_id: String = sqlx::query_scalar(
            "SELECT id FROM radio_stations WHERE user_id=? AND seed_kind=? AND seed_id=? AND source='daily'",
        )
        .bind(user)
        .bind(seed_kind)
        .bind(seed_id)
        .fetch_one(&mut *db)
        .await?;
        sqlx::query("DELETE FROM radio_station_items WHERE station_id = ?")
            .bind(&station_id)
            .execute(&mut *db)
            .await?;
        for (position, item) in items.iter().enumerate() {
            sqlx::query(
                "INSERT INTO radio_station_items (station_id, position, recording_id) VALUES (?, ?, ?)",
            )
            .bind(&station_id)
            .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
            .bind(item)
            .execute(&mut *db)
            .await?;
        }
        sqlx::query("UPDATE radio_stations SET carousel_updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(&station_id)
            .execute(&mut *db)
            .await?;
        let issued = items.iter().map(String::as_str).collect::<Vec<_>>();
        record_issuances(db, user, "radio", &issued, now).await?;
    }
    Ok(())
}

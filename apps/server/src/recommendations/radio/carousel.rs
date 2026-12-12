use crate::auth::AuthFailure;
use crate::recommendations::config::{
    PER_ARTIST, PER_RELEASE, PER_WORK, RADIO_HEARD_MS, RADIO_HEARD_RELAX_MS, RADIO_START,
};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::pipeline;
use crate::recommendations::selection::score_map;
use crate::recommendations::Candidate;
use sqlx::SqliteConnection;
use std::collections::HashSet;

pub(crate) async fn rebuild_daily_carousels(
    transaction: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let stale: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, seed_kind, seed_id FROM radio_stations
         WHERE user_id = ? AND source = 'daily'
           AND (carousel_updated_at IS NULL OR carousel_updated_at <= ?)
         ORDER BY seed_kind, seed_id",
    )
    .bind(user)
    .bind(now - RADIO_HEARD_MS)
    .fetch_all(&mut *transaction)
    .await?;
    if stale.is_empty() {
        return Ok(());
    }
    let pool = pipeline::build_pool(transaction, user, None, now).await?;
    let mut heard = pipeline::recently_heard(transaction, user, RADIO_HEARD_MS, now).await?;
    let mut relaxed =
        pipeline::recently_heard(transaction, user, RADIO_HEARD_RELAX_MS, now).await?;
    for (station_id, seed_kind, seed_id) in stale {
        let boost = pool.seed_boost(Some((seed_kind.as_str(), seed_id.as_str())), now);
        let scores = score_map(&pool, &pool.candidates, user, &station_id, now, boost);
        // Семя станции не подпадает под окно прослушивания, как при явном запуске.
        if seed_kind == "recording" {
            heard.remove(seed_id.as_str());
            relaxed.remove(seed_id.as_str());
        }
        let eligible = pipeline::soft_candidates(&pool.candidates, &heard, &relaxed, RADIO_START);
        let mut items: Vec<Candidate> = Vec::new();
        if seed_kind == "recording" {
            if let Some(candidate) = eligible.iter().find(|c| c.id == seed_id) {
                items.push(candidate.clone());
            }
        }
        let used: HashSet<String> = items.iter().map(|c| c.id.clone()).collect();
        let rest: Vec<Candidate> = eligible
            .iter()
            .filter(|c| !used.contains(&c.id))
            .cloned()
            .collect();
        let seed_ref = (seed_kind == "recording").then_some(seed_id.as_str());
        items.extend(pipeline::diversify(
            rest,
            &scores,
            RADIO_START - items.len(),
            PER_ARTIST,
            PER_RELEASE,
            PER_WORK,
            seed_ref,
            &pool,
        ));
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

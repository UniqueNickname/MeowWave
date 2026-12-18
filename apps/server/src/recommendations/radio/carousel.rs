use super::snapshot::{self, Snapshot};
use crate::auth::AuthFailure;
use crate::recommendations::collections::storage::RunItem;
use crate::recommendations::models::SeedKind;
use sqlx::SqliteConnection;
use std::collections::HashSet;

pub(super) struct PreparedCarousel {
    pub(super) seed_kind: String,
    pub(super) seed_id: String,
    pub(super) items: Vec<RunItem>,
    draft: Snapshot,
}

/// Select carousel items before any station writes, within the same deferred snapshot.
pub(super) async fn prepare_daily_carousels(
    db: &mut SqliteConnection,
    user: &str,
    wanted: &HashSet<(String, String)>,
    now: i64,
    rerun: bool,
) -> Result<Vec<PreparedCarousel>, AuthFailure> {
    let start = crate::recommendations::current_slots(db, now)
        .await?
        .daily_started_at;
    let mut seeds: Vec<_> = wanted.iter().collect();
    seeds.sort_unstable();
    let mut prepared = Vec::new();
    for (seed_kind, seed_id) in seeds {
        let station: Option<(String, Option<i64>)> = sqlx::query_as(
            "SELECT source,carousel_updated_at FROM radio_stations WHERE user_id=? AND seed_kind=? AND seed_id=?",
        ).bind(user).bind(seed_kind).bind(seed_id).fetch_optional(&mut *db).await?;
        if station.is_some_and(|(source, updated)| {
            source != "daily" || (!rerun && updated.is_some_and(|at| at >= start))
        }) {
            continue;
        }
        let (draft, candidates) = snapshot::prepare(
            db,
            user,
            SeedKind::from_storage(seed_kind),
            seed_id,
            now,
            false,
        )
        .await?;
        prepared.push(PreparedCarousel {
            seed_kind: seed_kind.clone(),
            seed_id: seed_id.clone(),
            items: candidates.iter().map(RunItem::from).collect(),
            draft,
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
        draft,
    } in prepared
    {
        if items.is_empty() {
            continue;
        }
        let station: String = sqlx::query_scalar(
            "SELECT id FROM radio_stations WHERE user_id=? AND seed_kind=? AND seed_id=? AND source='daily'",
        ).bind(user).bind(&seed_kind).bind(&seed_id).fetch_one(&mut *db).await?;
        draft.publish(db, &station, now).await?;
    }
    Ok(())
}

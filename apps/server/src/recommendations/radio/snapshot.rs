//! Immutable station revisions; radio playback never regenerates a batch.
use serde_json::Value;
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;
use crate::recommendations::{generation, models::SeedKind, responses, Candidate};

#[derive(sqlx::FromRow)]
pub(crate) struct Snapshot {
    pub(crate) revision: i64,
    pub(crate) target_size: i64,
    pub(crate) generated_at: i64,
    items: String,
    evidence: String,
}

impl Snapshot {
    pub(crate) fn evidence(&self) -> Result<Value, AuthFailure> {
        serde_json::from_str(&self.evidence).map_err(|_| AuthFailure::Unavailable)
    }

    pub(crate) async fn rendered(
        &self,
        db: &mut SqliteConnection,
    ) -> Result<Vec<Value>, AuthFailure> {
        let mut items: Vec<Value> =
            serde_json::from_str(&self.items).map_err(|_| AuthFailure::Unavailable)?;
        responses::hydrate_items(db, &mut items).await?;
        // If a redirect merged two old members, keep only the first canonical
        // occurrence. Do not backfill or change the persisted revision.
        let mut seen = std::collections::HashSet::new();
        items.retain(|item| {
            item["recording"].is_object()
                && item["recording_id"]
                    .as_str()
                    .is_some_and(|id| seen.insert(id.to_owned()))
        });
        for (position, item) in items.iter_mut().enumerate() {
            item["position"] = serde_json::json!(position);
        }
        Ok(items)
    }

    pub(super) fn has_tracks(&self) -> bool {
        self.items != "[]"
    }

    pub(crate) async fn publish(
        mut self,
        db: &mut SqliteConnection,
        station: &str,
        now: i64,
    ) -> Result<Self, AuthFailure> {
        self.generated_at = now;
        self.revision = sqlx::query_scalar(
            "INSERT INTO radio_station_snapshots
               (station_id,revision,target_size,generated_at,items,evidence)
             SELECT ?1,coalesce(max(revision),0)+1,?2,?3,?4,?5
             FROM radio_station_snapshots WHERE station_id=?1 RETURNING revision",
        )
        .bind(station)
        .bind(self.target_size)
        .bind(now)
        .bind(&self.items)
        .bind(&self.evidence)
        .fetch_one(&mut *db)
        .await?;
        // Existing clients/listening views still read the latest projection.
        // Older revisions and all stream receipts remain immutable.
        sqlx::query("DELETE FROM radio_station_items WHERE station_id=?")
            .bind(station)
            .execute(&mut *db)
            .await?;
        sqlx::query(
            "INSERT INTO radio_station_items(station_id,position,recording_id)
             SELECT ?1,CAST(j.key AS INTEGER),json_extract(j.value,'$.recording_id')
             FROM json_each(?2) j",
        )
        .bind(station)
        .bind(&self.items)
        .execute(&mut *db)
        .await?;
        sqlx::query("UPDATE radio_stations SET carousel_updated_at=? WHERE id=?")
            .bind(now)
            .bind(station)
            .execute(db)
            .await?;
        Ok(self)
    }
}

pub(crate) async fn latest(
    db: &mut SqliteConnection,
    station: &str,
) -> Result<Option<Snapshot>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT revision,target_size,generated_at,items,evidence FROM radio_station_snapshots
         WHERE station_id=? ORDER BY revision DESC LIMIT 1",
    )
    .bind(station)
    .fetch_optional(db)
    .await?)
}

pub(crate) async fn prepare(
    db: &mut SqliteConnection,
    user: &str,
    kind: SeedKind,
    seed: &str,
    now: i64,
    probe_catalog: bool,
) -> Result<(Snapshot, Vec<Candidate>), AuthFailure> {
    let target_size: i64 =
        sqlx::query_scalar("SELECT target_size FROM radio_snapshot_config WHERE id=1")
            .fetch_one(&mut *db)
            .await?;
    let limit = usize::try_from(target_size).map_err(|_| AuthFailure::Unavailable)?;
    let candidates = super::queue::select(db, user, kind, seed, limit, now).await?;
    let mut evidence = generation::item_evidence(db, user, &candidates, probe_catalog).await?;
    evidence["station_policy"] = serde_json::json!("fixed-radio-v1");
    let items: Vec<_> = candidates
        .iter()
        .enumerate()
        .map(|(position, item)| {
            responses::item_json(
                position as i64,
                item.id.clone(),
                item.release_id.clone(),
                &item.scoring_source,
            )
        })
        .collect();
    let data = Snapshot {
        revision: 0,
        target_size,
        generated_at: now,
        items: serde_json::to_string(&items).map_err(|_| AuthFailure::Unavailable)?,
        evidence: serde_json::to_string(&evidence).map_err(|_| AuthFailure::Unavailable)?,
    };
    Ok((data, candidates))
}

pub(crate) fn retain_previous(prior: Option<Snapshot>, proposed: Snapshot) -> Snapshot {
    if !proposed.has_tracks() {
        prior.filter(Snapshot::has_tracks).unwrap_or(proposed)
    } else {
        proposed
    }
}

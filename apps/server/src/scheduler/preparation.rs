//! Durable readiness for the common preparation cycle. No import or indexing.
use sqlx::SqlitePool;

use super::{calendar::mechanism, queue};

#[derive(PartialEq, Eq)]
pub(super) enum Readiness {
    Waiting,
    Ready,
    Prepared,
}

const KIND: &str = "recommendation_prepare";

pub(super) async fn ready(
    database: &SqlitePool,
    now: i64,
    prepare_profiles: bool,
    clock: &impl Fn() -> Result<i64, sqlx::Error>,
) -> Result<Readiness, sqlx::Error> {
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let calendar = mechanism(&mut tx, "prepare", now).await?;
    if !calendar.enabled || calendar.slot.starts < calendar.automatic_after {
        tx.commit().await?;
        return Ok(Readiness::Ready);
    }
    let (slot, state) = sqlx::query_as::<_, (String, String)>(
        "SELECT slot,status FROM jobs WHERE kind=? AND scope='global'
         ORDER BY slot DESC LIMIT 1",
    )
    .bind(KIND)
    .fetch_optional(&mut *tx)
    .await?
    .unwrap_or_default();
    if slot >= calendar.slot.date && state == "succeeded" {
        tx.commit().await?;
        return Ok(Readiness::Ready);
    }
    sqlx::query(
        "UPDATE jobs SET status='superseded',lease_until=NULL,finished_at=?3
         WHERE kind=?1 AND scope='global' AND slot<>?2
          AND (status IN ('queued','retry') OR (status='running' AND lease_until<=?3))",
    )
    .bind(KIND)
    .bind(&calendar.slot.date)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO jobs (id,kind,scope,slot,status,scheduled_at,next_attempt_at,enqueued_at)
         VALUES (lower(hex(randomblob(16))),?1,'global',?2,'queued',?3,?4,?4)
         ON CONFLICT(kind,scope,slot) DO NOTHING",
    )
    .bind(KIND)
    .bind(&calendar.slot.date)
    .bind(calendar.slot.starts)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    let Some(job) = queue::claim_global(database, now, KIND).await? else {
        return Ok(Readiness::Waiting);
    };
    // Reuse the existing bounded profile worker. Its independent debounce
    // remains in effect, so absent/new profiles may use the non-vector path.
    if prepare_profiles && crate::sync::poll_taste_refresh(database).await.is_err() {
        queue::retry(database, &job, clock()?, "RECOMMENDATION_PREPARE_FAILED").await?;
        return Ok(Readiness::Waiting);
    }
    let generation = if prepare_profiles {
        catalog_generation().await
    } else {
        None
    };
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let finished = clock()?;
    if !queue::owns_lease(&mut tx, &job, finished).await? {
        tx.commit().await?;
        return Ok(Readiness::Waiting);
    }
    let current = mechanism(&mut tx, "prepare", finished).await?;
    if !current.enabled || current.slot.date != job.slot {
        queue::supersede(&mut tx, &job, finished).await?;
        tx.commit().await?;
        return Ok(Readiness::Waiting);
    }
    let release_revision: i64 = sqlx::query_scalar(
        "SELECT revision FROM recommendation_release_revision WHERE singleton=1",
    )
    .fetch_one(&mut *tx)
    .await?;
    sqlx::query("UPDATE jobs SET details=? WHERE id=? AND fence=?")
        .bind(
            serde_json::json!({
                "local_catalog_generation": generation,
                "release_catalog_revision": release_revision,
            })
            .to_string(),
        )
        .bind(&job.id)
        .bind(job.fence)
        .execute(&mut *tx)
        .await?;
    queue::complete(&mut tx, &job, finished).await?;
    tx.commit().await?;
    Ok(Readiness::Prepared)
}

async fn catalog_generation() -> Option<String> {
    let root = crate::catalog::recommendation_snapshot_root()?;
    let snapshot = tokio::time::timeout(
        std::time::Duration::from_millis(350),
        meowwave_native_music::catalog_snapshot::Snapshot::open(&root),
    )
    .await
    .ok()??;
    Some(snapshot.id)
}

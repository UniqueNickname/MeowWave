//! Durable metadata review queue. No source is promoted on descriptive similarity.
use std::{sync::Arc, time::Duration};

use serde_json::json;
use sqlx::SqliteConnection;

use crate::{
    auth::{now_ms, AuthFailure},
    metadata::resolver::{self, Evidence},
};

use super::Catalog;

pub(super) async fn enqueue(db: &mut SqliteConnection, id: &str) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO metadata_enrichment
            (recording_id,status,attempt,next_attempt_at,observed_revision)
         SELECT id,'pending',0,0,revision FROM recordings WHERE id=? AND merged_to IS NULL
         AND NOT EXISTS (SELECT 1 FROM catalog_external_ids WHERE recording_id=recordings.id)
         ON CONFLICT(recording_id) DO NOTHING",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
}

pub(super) fn start(catalog: &Arc<Catalog>) {
    if catalog.metadata.is_none() && catalog.discovery.is_none() {
        return;
    }
    // Deezer discovery must not wait behind slow MusicBrainz enrichment.
    if catalog.discovery.is_some() {
        let discovery_catalog = Arc::downgrade(catalog);
        tokio::spawn(async move {
            let period = Duration::from_secs(30);
            let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
            ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            loop {
                ticks.tick().await;
                let Some(catalog) = discovery_catalog.upgrade() else {
                    break;
                };
                let (artists, tracks) = tokio::join!(
                    super::recommendation_metadata::refresh_relations(&catalog),
                    super::recommendation_tracks::refresh_interest(&catalog),
                );
                if artists.is_err() {
                    eprintln!("Recommendation artist relations refresh failed");
                }
                if tracks.is_err() {
                    eprintln!("Recommendation track relations refresh failed");
                }
            }
        });
    }
    // Release discovery starts immediately and is not delayed by metadata review.
    let releases_catalog = Arc::downgrade(catalog);
    tokio::spawn(async move {
        if let (Some(catalog), Some(now)) = (releases_catalog.upgrade(), now_ms()) {
            if super::recommendation_releases::recover_missing(&catalog.database, now)
                .await
                .is_err()
            {
                eprintln!("Recommendation release startup recovery failed");
            }
        }
        let mut ticks = tokio::time::interval(Duration::from_secs(30));
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            let Some(catalog) = releases_catalog.upgrade() else {
                break;
            };
            let (official, discovery) = tokio::join!(
                super::recommendation_releases::refresh(&catalog),
                super::recommendation_releases::deezer::refresh(&catalog),
            );
            if official.is_err() || discovery.is_err() {
                eprintln!("Recommendation release discovery failed");
            }
        }
    });
    let catalog = Arc::downgrade(catalog);
    tokio::spawn(async move {
        let period = Duration::from_secs(30);
        let mut ticks = tokio::time::interval_at(tokio::time::Instant::now() + period, period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            let Some(catalog) = catalog.upgrade() else {
                break;
            };
            if catalog.metadata.is_some() && process(&catalog).await.is_err() {
                eprintln!("Metadata enrichment attempt failed");
            }
            if super::recommendation_metadata::refresh(&catalog)
                .await
                .is_err()
            {
                eprintln!("Recommendation metadata refresh failed");
            }
        }
    });
}

#[derive(sqlx::FromRow)]
struct Pending {
    id: String,
    title: String,
    duration_ms: Option<i64>,
    version_kind: String,
    revision: i64,
    attempt: i64,
    artists: String,
}

async fn process(catalog: &Catalog) -> Result<(), AuthFailure> {
    let provider = catalog.metadata.as_ref().ok_or(AuthFailure::Unavailable)?;
    if !provider.ready_for_background() {
        return Ok(());
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let pending: Option<Pending> = sqlx::query_as(
        "SELECT r.id,r.title,r.duration_ms,r.version_kind,r.revision,q.attempt,
            (SELECT json_group_array(a.name ORDER BY c.position) FROM recording_credits c
             JOIN artists a ON a.id=c.artist_id WHERE c.recording_id=r.id) AS artists
         FROM metadata_enrichment q JOIN recordings r ON r.id=q.recording_id
         WHERE q.status='pending' AND q.next_attempt_at<=? AND r.merged_to IS NULL
         ORDER BY q.next_attempt_at,r.id LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&catalog.database)
    .await?;
    let Some(pending) = pending else {
        return Ok(());
    };
    let artists: Vec<String> =
        serde_json::from_str(&pending.artists).map_err(|_| AuthFailure::Unavailable)?;
    let title = resolver::title_key(&pending.title);
    let result = provider
        .search_recordings(&title, artists.first().map(String::as_str), 0)
        .await;
    let evidence = Evidence {
        title: &pending.title,
        artists: &artists,
        duration_ms: pending.duration_ms.and_then(|ms| u64::try_from(ms).ok()),
        version: Some(&pending.version_kind),
        verified_mbid: None,
    };
    let (status, candidates) = match result {
        Ok(result) if !result.stale => {
            let mut candidates = result
                .data
                .map(|page| page.recordings)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|recording| {
                    resolver::score(&evidence, &recording).map(|score| (score, recording))
                })
                .collect::<Vec<_>>();
            candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
            candidates.dedup_by_key(|entry| entry.1.id);
            let candidates = candidates.into_iter().take(5).map(|(score,r)|json!({
                "mbid":r.id,"score":score,"title":r.title,"duration_ms":r.length,
                "artists":r.artist_credit.iter().map(|credit|&credit.name).collect::<Vec<_>>(),
                "disambiguation":r.disambiguation,
                "releases":r.releases.iter().take(10).map(|release|json!({"mbid":release.id,"title":release.title})).collect::<Vec<_>>()
            })).collect::<Vec<_>>();
            let payload =
                serde_json::to_string(&candidates).map_err(|_| AuthFailure::Unavailable)?;
            if payload.len() > 262144 {
                ("failed", None)
            } else if candidates.is_empty() {
                ("unmatched", Some(payload))
            } else {
                ("review", Some(payload))
            }
        }
        Ok(_) => return Ok(()),
        Err(
            crate::metadata::MetadataError::Busy
            | crate::metadata::MetadataError::RateLimited
            | crate::metadata::MetadataError::Unavailable,
        ) => return Ok(()),
        Err(crate::metadata::MetadataError::Invalid) => ("unmatched", None),
        _ if pending.attempt >= 7 => ("failed", None),
        _ => ("pending", None),
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let next = now.saturating_add(60_000_i64 * (1_i64 << pending.attempt.clamp(0, 7)));
    // Revision and merge guard: never apply evidence to a changed recording.
    sqlx::query(
        "UPDATE metadata_enrichment SET status=?, candidates=?, attempt=attempt+1,
        observed_at=?, next_attempt_at=?, observed_revision=?
        WHERE recording_id=? AND status='pending' AND attempt=?
        AND EXISTS (SELECT 1 FROM recordings WHERE id=? AND revision=? AND merged_to IS NULL)",
    )
    .bind(status)
    .bind(candidates)
    .bind(now)
    .bind(next)
    .bind(pending.revision)
    .bind(&pending.id)
    .bind(pending.attempt)
    .bind(&pending.id)
    .bind(pending.revision)
    .execute(&catalog.database)
    .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn queue_is_idempotent_and_does_not_modify_recording() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::open_database(&dir.path().join("test.sqlite"))
            .await
            .unwrap();
        let mut tx = db.begin().await.unwrap();
        sqlx::query(
            "INSERT INTO recordings (id,title,sort_key,version_kind,added_at,revision)
            VALUES ('track','Track','track','unknown',0,1)",
        )
        .execute(&mut *tx)
        .await
        .unwrap();
        enqueue(&mut tx, "track").await.unwrap();
        enqueue(&mut tx, "track").await.unwrap();
        let row: (i64, String) =
            sqlx::query_as("SELECT count(*),min(status) FROM metadata_enrichment")
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(row, (1, "pending".to_owned()));
        let title: String = sqlx::query_scalar("SELECT title FROM recordings WHERE id='track'")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(title, "Track");
    }
}

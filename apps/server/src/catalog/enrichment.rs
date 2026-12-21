//! Durable metadata review queue. No source is promoted on descriptive similarity.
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
         AND NOT EXISTS (SELECT 1 FROM catalog_external_ids
                         WHERE recording_id=recordings.id AND provider='musicbrainz')
         ON CONFLICT(recording_id) DO NOTHING",
    )
    .bind(id)
    .execute(db)
    .await?;
    Ok(())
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
    mbid: Option<String>,
}

const LEASE_MS: i64 = 120_000;
const DEFER_MS: i64 = 60_000;
const EXPLICIT_COOLDOWN_MS: i64 = 3_600_000;

#[derive(serde::Serialize, sqlx::FromRow)]
pub(super) struct RefreshState {
    status: String,
    next_attempt_at: i64,
    observed_at: Option<i64>,
}

pub(super) async fn request(
    db: &mut SqliteConnection,
    id: &str,
    now: i64,
) -> Result<RefreshState, AuthFailure> {
    // A terminal job may be requested again after its cooldown or after new
    // evidence changes the revision. Pending jobs are never reset by clicks.
    sqlx::query(
        "INSERT INTO metadata_enrichment(recording_id,status,attempt,next_attempt_at,observed_revision)
         SELECT id,'pending',0,?2,revision FROM recordings WHERE id=?1 AND merged_to IS NULL
         ON CONFLICT(recording_id) DO UPDATE SET status='pending',attempt=0,
             candidates=NULL,next_attempt_at=excluded.next_attempt_at,
             observed_revision=excluded.observed_revision
         WHERE metadata_enrichment.status<>'pending'
           AND (coalesce(metadata_enrichment.observed_at,0)<=?3
                OR metadata_enrichment.observed_revision<>excluded.observed_revision)",
    ).bind(id).bind(now).bind(now.saturating_sub(EXPLICIT_COOLDOWN_MS)).execute(&mut *db).await?;
    sqlx::query_as(
        "SELECT status,next_attempt_at,observed_at FROM metadata_enrichment WHERE recording_id=?",
    )
    .bind(id)
    .fetch_optional(db)
    .await?
    .ok_or(AuthFailure::TrackNotFound)
}

pub(crate) async fn poll(catalog: &Catalog) {
    // The existing maintenance worker calls this after the local maintenance
    // pass. A stalled provider must not hold the worker or a DB transaction.
    let result = tokio::time::timeout(std::time::Duration::from_secs(25), process(catalog)).await;
    if !matches!(result, Ok(Ok(()))) {
        eprintln!("Catalog enrichment deferred: bounded worker pass did not complete");
    }
}

async fn claim(catalog: &Catalog, now: i64) -> Result<Option<(Pending, i64)>, AuthFailure> {
    let pending: Option<Pending> = sqlx::query_as(
        "SELECT r.id,r.title,r.duration_ms,r.version_kind,r.revision,q.attempt,
            (SELECT json_group_array(a.name ORDER BY c.position) FROM recording_credits c
             JOIN artists a ON a.id=c.artist_id WHERE c.recording_id=r.id) AS artists,
            (SELECT e.external_id FROM catalog_external_ids e WHERE e.recording_id=r.id
             AND e.provider='musicbrainz' AND e.entity_kind='recording' AND e.verified=1) AS mbid
         FROM metadata_enrichment q JOIN recordings r ON r.id=q.recording_id
         WHERE q.status='pending' AND q.next_attempt_at<=? AND r.merged_to IS NULL
         ORDER BY q.next_attempt_at,r.id LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&catalog.database)
    .await?;
    let Some(pending) = pending else {
        return Ok(None);
    };
    let lease = now.saturating_add(LEASE_MS);
    let grabbed = sqlx::query(
        "UPDATE metadata_enrichment SET next_attempt_at=?1,observed_revision=?3
         WHERE recording_id=?2 AND status='pending' AND next_attempt_at<=?4 AND attempt=?5
           AND EXISTS(SELECT 1 FROM recordings WHERE id=?2 AND revision=?3 AND merged_to IS NULL)",
    )
    .bind(lease)
    .bind(&pending.id)
    .bind(pending.revision)
    .bind(now)
    .bind(pending.attempt)
    .execute(&catalog.database)
    .await?
    .rows_affected();
    Ok((grabbed == 1).then_some((pending, lease)))
}

async fn process(catalog: &Catalog) -> Result<(), AuthFailure> {
    let Some(provider) = catalog.metadata.as_ref() else {
        return Ok(());
    };
    if !provider.available_for_background().await {
        return Ok(());
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let Some((pending, lease)) = claim(catalog, now).await? else {
        return Ok(());
    };
    if let Some(mbid) = pending.mbid.as_ref() {
        let id = uuid::Uuid::parse_str(mbid).map_err(|_| AuthFailure::Unavailable)?;
        return match provider.recording(id).await {
            Ok(result) if !result.stale => match result.data {
                Some(value) => {
                    finish(
                        catalog,
                        &pending,
                        lease,
                        "verified",
                        None,
                        Some(value),
                        true,
                    )
                    .await
                }
                None => finish(catalog, &pending, lease, "unmatched", None, None, true).await,
            },
            Ok(_) => defer(catalog, &pending, lease).await,
            Err(error) => failure(catalog, &pending, lease, error).await,
        };
    }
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
            let recordings: Vec<crate::metadata::Recording> =
                result.data.map(|page| page.recordings).unwrap_or_default();
            // AI is the priority decision-maker over the full candidate set,
            // including the candidates the conservative algorithm excludes.
            let verdict = match crate::ai::Settings::read(&catalog.database).await.ok() {
                Some(settings) => {
                    crate::ai::decisions::recording(
                        &catalog.database,
                        &settings,
                        &evidence,
                        &recordings,
                    )
                    .await
                }
                None => None,
            };
            if let Some(verdict) = verdict {
                return ai_finish(catalog, &pending, lease, &evidence, &recordings, verdict).await;
            }
            let mut candidates = recordings
                .into_iter()
                .filter_map(|recording| {
                    resolver::score(&evidence, &recording).map(|score| (score, recording))
                })
                .collect::<Vec<_>>();
            candidates.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
            candidates.dedup_by_key(|entry| entry.1.id);
            let candidates = candidates
                .into_iter()
                .take(5)
                .map(|(score, value)| {
                    crate::metadata::candidate::ReviewCandidate::new(value, score, now)
                })
                .collect::<Vec<_>>();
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
        Ok(_) => return defer(catalog, &pending, lease).await,
        Err(error) => return failure(catalog, &pending, lease, error).await,
    };
    finish(catalog, &pending, lease, status, candidates, None, true).await
}

/// The AI decision is executed after the program validated the identifier:
/// a match links the verified MBID, a review keeps the human in the loop.
async fn ai_finish(
    catalog: &Catalog,
    pending: &Pending,
    lease: i64,
    evidence: &Evidence<'_>,
    recordings: &[crate::metadata::Recording],
    verdict: crate::ai::RecordingVerdict,
) -> Result<(), AuthFailure> {
    use crate::ai::RecordingVerdict::{Review, Unmatched, Verified};
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    match verdict {
        Verified {
            mbid,
            confidence: _,
        } => {
            let exact = recordings
                .iter()
                .find(|recording| recording.id == mbid)
                .cloned();
            finish(catalog, pending, lease, "verified", None, exact, true).await
        }
        Review { mbid, confidence } => {
            // The AI-selected candidate leads the review list; the algorithm's
            // remaining scored candidates fill the rest of the budget.
            let mut candidates = recordings
                .iter()
                .find(|recording| recording.id == mbid)
                .map(|recording| {
                    vec![crate::metadata::candidate::ReviewCandidate::new(
                        recording.clone(),
                        confidence,
                        now,
                    )]
                })
                .unwrap_or_default();
            let mut rest = recordings
                .iter()
                .filter(|recording| recording.id != mbid)
                .filter_map(|recording| {
                    resolver::score(evidence, recording).map(|score| (score, recording))
                })
                .collect::<Vec<_>>();
            rest.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.id.cmp(&b.1.id)));
            rest.dedup_by_key(|entry| entry.1.id);
            candidates.extend(rest.into_iter().take(4).map(|(score, value)| {
                crate::metadata::candidate::ReviewCandidate::new(value.clone(), score, now)
            }));
            let payload =
                serde_json::to_string(&candidates).map_err(|_| AuthFailure::Unavailable)?;
            finish(catalog, pending, lease, "review", Some(payload), None, true).await
        }
        Unmatched => {
            finish(
                catalog,
                pending,
                lease,
                "unmatched",
                Some("[]".to_owned()),
                None,
                true,
            )
            .await
        }
    }
}

async fn failure(
    catalog: &Catalog,
    pending: &Pending,
    lease: i64,
    error: crate::metadata::MetadataError,
) -> Result<(), AuthFailure> {
    use crate::metadata::MetadataError;
    match error {
        MetadataError::Busy | MetadataError::RateLimited | MetadataError::Unavailable => {
            defer(catalog, pending, lease).await
        }
        MetadataError::Invalid => {
            finish(catalog, pending, lease, "unmatched", None, None, true).await
        }
        _ => {
            finish(
                catalog,
                pending,
                lease,
                if pending.attempt >= 7 {
                    "failed"
                } else {
                    "pending"
                },
                None,
                None,
                true,
            )
            .await
        }
    }
}

async fn defer(catalog: &Catalog, pending: &Pending, lease: i64) -> Result<(), AuthFailure> {
    finish(catalog, pending, lease, "pending", None, None, false).await
}

async fn finish(
    catalog: &Catalog,
    pending: &Pending,
    lease: i64,
    status: &str,
    candidates: Option<String>,
    exact: Option<crate::metadata::Recording>,
    attempted: bool,
) -> Result<(), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let next = now.saturating_add(DEFER_MS * (1_i64 << pending.attempt.clamp(0, 7)));
    let mut db = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let won = sqlx::query(
        "UPDATE metadata_enrichment SET status=?1,candidates=?2,attempt=attempt+?3,
           observed_at=CASE WHEN ?3=1 THEN ?4 ELSE observed_at END, next_attempt_at=?5
         WHERE recording_id=?6 AND status='pending' AND attempt=?7 AND next_attempt_at=?8
           AND EXISTS(SELECT 1 FROM recordings WHERE id=?6 AND revision=?9 AND merged_to IS NULL)",
    )
    .bind(status)
    .bind(candidates)
    .bind(i64::from(attempted))
    .bind(now)
    .bind(next)
    .bind(&pending.id)
    .bind(pending.attempt)
    .bind(lease)
    .bind(pending.revision)
    .execute(&mut *db)
    .await?
    .rows_affected();
    if won == 1 {
        if let Some(exact) = exact {
            super::release_import::gaps::recording(&mut db, &pending.id, &exact, now).await?;
            sqlx::query("UPDATE metadata_enrichment SET observed_revision=(SELECT revision FROM recordings WHERE id=?1) WHERE recording_id=?1")
                .bind(&pending.id).execute(&mut *db).await?;
        }
    }
    db.commit().await?;
    Ok(())
}

#[cfg(test)]
mod tests;

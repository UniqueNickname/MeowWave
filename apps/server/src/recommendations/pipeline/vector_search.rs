//! Exact, bounded-memory retrieval from one trusted and admitted model space.
use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashSet};
use std::time::Duration;

use sqlx::SqliteConnection;
use tokio::sync::Semaphore;
use tokio::time::{timeout_at, Instant};

use super::{ModelProfile, EMBEDDING_BLOCK};
use crate::auth::AuthFailure;

const TOP_K: usize = 200;
const SEARCH_TIME: Duration = Duration::from_secs(6);
static SCAN_SLOT: Semaphore = Semaphore::const_new(1);

#[derive(Debug, PartialEq, Eq)]
pub(in crate::recommendations::pipeline) enum FallbackReason {
    Busy,
    Deadline,
}

#[derive(Debug, PartialEq, Eq)]
pub(in crate::recommendations::pipeline) enum Nearest {
    Complete(Vec<String>),
    Fallback(FallbackReason),
}

struct Hit {
    score: f64,
    id: String,
}

impl Ord for Hit {
    fn cmp(&self, other: &Self) -> Ordering {
        // The worst hit is the heap head. Lexical ID wins exact ties.
        other
            .score
            .total_cmp(&self.score)
            .then_with(|| self.id.cmp(&other.id))
    }
}

impl PartialOrd for Hit {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl PartialEq for Hit {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other).is_eq()
    }
}

impl Eq for Hit {}

pub(in crate::recommendations::pipeline) async fn nearest(
    db: &mut SqliteConnection,
    profile: &ModelProfile,
    excluded: &HashSet<&str>,
    user: Option<&str>,
) -> Result<Nearest, AuthFailure> {
    guarded(&SCAN_SLOT, db, profile, excluded, user).await
}

async fn guarded(
    slots: &Semaphore,
    db: &mut SqliteConnection,
    profile: &ModelProfile,
    excluded: &HashSet<&str>,
    user: Option<&str>,
) -> Result<Nearest, AuthFailure> {
    let Ok(_permit) = slots.try_acquire() else {
        return Ok(Nearest::Fallback(FallbackReason::Busy));
    };
    exact(db, profile, excluded, user, Instant::now() + SEARCH_TIME).await
}

// Limit before filtering individual recordings: even a block of entirely
// merged/disliked rows advances the keyset without making SQL scan ahead.
const PAGE_SQL: &str = "WITH keys AS MATERIALIZED (
    SELECT recording_id, dim, vector FROM embeddings
    WHERE model_id=?1 AND version=?2 AND trust=1 AND recording_id>?4
    ORDER BY recording_id LIMIT ?6
)
SELECT k.recording_id, CASE
    WHEN k.dim=?3 AND r.id IS NOT NULL AND r.merged_to IS NULL
      AND (?5 IS NULL OR NOT EXISTS(
        SELECT 1 FROM recommendation_credits c
        JOIN disliked_artists d ON d.user_id=?5 AND d.artist_id=c.artist_id
        WHERE c.recording_id=k.recording_id AND c.role='credited'
      ))
    THEN k.vector END
FROM keys k
JOIN embedding_models m ON m.id=?1 AND m.version=?2 AND m.dim=?3 AND m.status='allowed'
LEFT JOIN recordings r ON r.id=k.recording_id
ORDER BY k.recording_id";

struct Prepared {
    unit_centroids: Vec<Vec<f64>>,
    scratch: Vec<f64>,
    dimension: usize,
}

impl Prepared {
    fn new(profile: &ModelProfile) -> Self {
        let unit_centroids = profile
            .centroids
            .iter()
            .filter_map(|centroid| {
                let norm = centroid
                    .iter()
                    .map(|x| f64::from(*x).powi(2))
                    .sum::<f64>()
                    .sqrt();
                (centroid.len() == profile.dim && norm.is_finite() && norm > 0.0)
                    .then(|| centroid.iter().map(|x| f64::from(*x) / norm).collect())
            })
            .collect();
        Self {
            unit_centroids,
            scratch: Vec::with_capacity(profile.dim),
            dimension: profile.dim,
        }
    }

    fn cosine_scores<'a>(&'a mut self, blob: &[u8]) -> Option<impl Iterator<Item = f64> + use<'a>> {
        if blob.len() != self.dimension * 4 || self.unit_centroids.is_empty() {
            return None;
        }
        self.scratch.clear();
        let mut sum = 0.0;
        for b in blob.as_chunks::<4>().0 {
            let x = f64::from(f32::from_le_bytes(*b));
            self.scratch.push(x);
            sum += x * x;
        }
        if !sum.is_finite() || sum == 0.0 {
            return None;
        }
        let norm = sum.sqrt();
        let scratch = &self.scratch;
        Some(self.unit_centroids.iter().map(move |centroid| {
            let dot = centroid
                .iter()
                .zip(scratch)
                .map(|(x, y)| x * y)
                .sum::<f64>();
            (dot / norm).clamp(-1.0, 1.0)
        }))
    }
}

pub(in crate::recommendations::pipeline) async fn nearest_per_direction(
    db: &mut SqliteConnection,
    profile: &ModelProfile,
    user: &str,
    excluded: &HashSet<&str>,
) -> Result<Vec<Vec<String>>, AuthFailure> {
    let _permit = SCAN_SLOT
        .try_acquire()
        .map_err(|_| AuthFailure::Unavailable)?;
    scan(
        db,
        profile,
        excluded,
        Some(user),
        Instant::now() + SEARCH_TIME,
        true,
    )
    .await?
    .map_err(|_| AuthFailure::Unavailable)
}

pub(super) async fn exact(
    db: &mut SqliteConnection,
    profile: &ModelProfile,
    excluded: &HashSet<&str>,
    user: Option<&str>,
    deadline: Instant,
) -> Result<Nearest, AuthFailure> {
    Ok(
        match scan(db, profile, excluded, user, deadline, false).await? {
            Ok(mut groups) => Nearest::Complete(groups.pop().unwrap_or_default()),
            Err(reason) => Nearest::Fallback(reason),
        },
    )
}

async fn scan(
    db: &mut SqliteConnection,
    profile: &ModelProfile,
    excluded: &HashSet<&str>,
    user: Option<&str>,
    deadline: Instant,
    per_direction: bool,
) -> Result<Result<Vec<Vec<String>>, FallbackReason>, AuthFailure> {
    let mut prepared = Prepared::new(profile);
    let count = if per_direction {
        prepared.unit_centroids.len()
    } else {
        1
    };
    let mut groups = (0..count)
        .map(|_| BinaryHeap::<Hit>::with_capacity(TOP_K))
        .collect::<Vec<_>>();
    let mut after = String::new();
    loop {
        if Instant::now() >= deadline {
            return Ok(Err(FallbackReason::Deadline));
        }
        let page = sqlx::query_as(PAGE_SQL)
            .bind(&profile.model)
            .bind(&profile.version)
            .bind(profile.dim as i64)
            .bind(&after)
            .bind(user)
            .bind(EMBEDDING_BLOCK as i64)
            .fetch_all(&mut *db);
        let Ok(rows) = timeout_at(deadline, page).await else {
            return Ok(Err(FallbackReason::Deadline));
        };
        let rows: Vec<(String, Option<Vec<u8>>)> = rows?;
        let last = rows.len() < EMBEDDING_BLOCK;
        if let Some((id, _)) = rows.last() {
            after.clone_from(id);
        }
        for (id, blob) in rows {
            if Instant::now() >= deadline {
                return Ok(Err(FallbackReason::Deadline));
            }
            if excluded.contains(id.as_str()) {
                continue;
            }
            let Some(scores) = blob
                .as_deref()
                .and_then(|data| prepared.cosine_scores(data))
            else {
                continue;
            };
            if per_direction {
                for (group, score) in groups.iter_mut().zip(scores) {
                    admit(group, &id, score);
                }
            } else if let Some(best) = scores.reduce(f64::max) {
                admit(&mut groups[0], &id, best);
            }
        }
        if last {
            if Instant::now() >= deadline {
                return Ok(Err(FallbackReason::Deadline));
            }
            return Ok(Ok(groups
                .into_iter()
                .map(|heap| {
                    heap.into_sorted_vec()
                        .into_iter()
                        .map(|hit| hit.id)
                        .collect()
                })
                .collect()));
        }
        // Cancellation of the caller drops the future and its scan permit.
        tokio::task::yield_now().await;
    }
}

fn admit(heap: &mut BinaryHeap<Hit>, id: &str, score: f64) {
    if score > 0.0 {
        let competitive = heap.len() < TOP_K
            || heap.peek().is_some_and(|last| {
                score > last.score || (score == last.score && id < last.id.as_str())
            });
        if competitive {
            let hit = Hit {
                score,
                id: id.into(),
            };
            if heap.len() < TOP_K {
                heap.push(hit);
            } else if let Some(mut worst) = heap.peek_mut() {
                *worst = hit;
            }
        }
    }
}

#[cfg(test)]
#[path = "vector_search_tests.rs"]
mod tests;

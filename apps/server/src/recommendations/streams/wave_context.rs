//! Bounded playback evidence for one wave, not the listener's durable dislikes.
use std::collections::{HashMap, HashSet};

use sqlx::SqliteConnection;

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::{pipeline, Candidate};
use pipeline::Pool;

pub(super) const MAX_ISSUED: usize = 2048;
const WINDOW_MS: i64 = 90 * 60_000;
const SIGNAL_LIMIT: usize = 12;
const RECENT: usize = 9;

#[derive(Default)]
pub(super) struct Context {
    pub seen: HashSet<String>,
    pub works: HashSet<String>,
    pub tail: Vec<String>,
    signals: Vec<Signal>,
}

#[derive(sqlx::FromRow)]
struct Signal {
    id: String,
    positive: bool,
    negative: bool,
}

#[derive(Default)]
pub(super) struct Direction {
    positive: Vec<Candidate>,
    negative: Vec<Candidate>,
    tail: Vec<Candidate>,
}

impl Context {
    pub(super) async fn load(
        db: &mut SqliteConnection,
        account: &ActiveAccount,
        stream: &str,
        issued: &[String],
        now: i64,
    ) -> Result<Self, AuthFailure> {
        let encoded = serde_json::to_string(issued).map_err(|_| AuthFailure::Unavailable)?;
        let roots: Vec<(String, String, String)> = sqlx::query_as(
            "WITH RECURSIVE ids(origin,id) AS (
              SELECT value,value FROM json_each(?)
              UNION SELECT i.origin,r.merged_to FROM ids i JOIN recordings r ON r.id=i.id
                WHERE r.merged_to IS NOT NULL
             ) SELECT i.origin,r.id,coalesce(r.work_id,r.id) FROM ids i JOIN recordings r ON r.id=i.id
             WHERE r.merged_to IS NULL",
        ).bind(&encoded).fetch_all(&mut *db).await?;
        let current: HashMap<_, _> = roots
            .iter()
            .map(|(old, id, _)| (old.as_str(), id.as_str()))
            .collect();
        let mut context = Self {
            seen: issued
                .iter()
                .cloned()
                .chain(roots.iter().map(|(_, id, _)| id.clone()))
                .collect(),
            works: roots.iter().map(|(_, _, work)| work.clone()).collect(),
            tail: issued
                .iter()
                .rev()
                .take(RECENT)
                .filter_map(|id| current.get(id.as_str()))
                .map(|id| (*id).to_owned())
                .collect(),
            signals: sqlx::query_as(
                "WITH recent AS (
                   SELECT p.recording_id, p.started_at, p.qualified, p.quick_skip, p.terminal
                   FROM playback_attempts p
                   WHERE p.user_id=?1 AND p.device_id=?2 AND p.started_at BETWEEN ?4 AND ?5
                     AND json_extract(p.context,'$.kind')='wave'
                     AND json_extract(p.context,'$.id')=?3
                     AND (p.qualified=1 OR p.quick_skip=1)
                   ORDER BY p.started_at DESC,p.attempt_id DESC LIMIT ?7
                 ), local AS (
                    SELECT recording_id AS id, started_at AS at,
                           qualified AND terminal IS NOT 'skip' AS positive, quick_skip AS negative
                    FROM recent
                    UNION ALL
                    SELECT l.entity_id,l.changed_at,1,0 FROM likes l
                    JOIN json_each(?6) j ON j.value=l.entity_id
                    WHERE l.user_id=?1 AND l.active AND l.changed_at BETWEEN ?4 AND ?5
                 ) SELECT id,positive,negative FROM local ORDER BY at DESC,id LIMIT ?7",
            )
            .bind(&account.user_id)
            .bind(&account.device_id)
            .bind(stream)
            .bind(now - WINDOW_MS)
            .bind(now)
            .bind(&encoded)
            .bind(SIGNAL_LIMIT as i64)
            .fetch_all(db)
            .await?,
        };
        context.signals.retain_mut(|signal| {
            if let Some(id) = current.get(signal.id.as_str()) {
                signal.id = (*id).into();
                true
            } else {
                context.seen.contains(&signal.id)
            }
        });
        Ok(context)
    }

    pub(super) async fn direction(
        &self,
        db: &mut SqliteConnection,
        account: &ActiveAccount,
        now: i64,
    ) -> Result<Direction, AuthFailure> {
        let ids: Vec<_> = self
            .signals
            .iter()
            .map(|s| &s.id)
            .chain(self.tail.iter())
            .cloned()
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        let anchors = pipeline::load_wave_references(db, &account.user_id, now, &ids).await?;
        let by_id: HashMap<_, _> = anchors.iter().map(|x| (x.id.as_str(), x)).collect();
        let mut used = HashSet::new();
        let mut out = Direction::default();
        for signal in &self.signals {
            let Some(item) = by_id.get(signal.id.as_str()).copied() else {
                continue;
            };
            if !used.insert(&item.work_id) {
                continue;
            }
            if signal.positive && out.positive.len() < 4 {
                out.positive.push(item.clone());
            }
            if signal.negative && out.negative.len() < 3 {
                out.negative.push(item.clone());
            }
        }
        out.tail = self
            .tail
            .iter()
            .filter_map(|id| by_id.get(id.as_str()).map(|x| (*x).clone()))
            .collect();
        Ok(out)
    }
}

impl Direction {
    fn proximity(item: &Candidate, anchors: &[Candidate]) -> f64 {
        anchors
            .iter()
            .enumerate()
            .map(|(index, anchor)| {
                let recency = 1.0 - 0.12 * index as f64;
                Pool::similarity(anchor, item) * recency
            })
            .fold(0.0, f64::max)
    }

    fn close(left: &Candidate, right: &Candidate) -> bool {
        if left.embedding_version.is_some() && left.embedding_version == right.embedding_version {
            if let Some(value) = left
                .embedding_vector
                .as_deref()
                .zip(right.embedding_vector.as_deref())
                .and_then(|(left, right)| crate::vector_math::cosine(left, right))
            {
                return value >= 0.60;
            }
        }
        Pool::similarity(left, right) >= 0.20
    }

    pub(super) fn relevance(&self, item: &Candidate) -> bool {
        // Two corroborating recent works steer hard. A single liked track or
        // two conflicting directions can nudge, but cannot flip, the batch.
        match self.positive.as_slice() {
            [first, second, ..] if Self::close(first, second) => {
                Self::close(item, first) || Self::close(item, second)
            }
            _ => true,
        }
    }

    pub(super) fn adjustment(&self, item: &Candidate) -> f64 {
        let positive = Self::proximity(item, &self.positive);
        let negative = Self::proximity(item, &self.negative);
        let continuity = Self::proximity(item, &self.tail[..self.tail.len().min(2)]);
        // Even a close single skip is a small temporary nudge, not a veto.
        let skip_weight = if self.negative.len() > 1 { 0.16 } else { 0.07 };
        (0.19 * positive - skip_weight * negative + 0.04 * continuity).clamp(-0.25, 0.25)
    }

    pub(super) fn trim_recent(&self, candidates: Vec<Candidate>) -> Vec<Candidate> {
        let mut window: std::collections::VecDeque<_> =
            self.tail.iter().rev().map(|item| &item.artists).collect();
        let mut selected = Vec::new();
        for item in &candidates {
            if item.artists.iter().any(|artist| {
                window
                    .iter()
                    .filter(|previous| previous.contains(artist))
                    .count()
                    >= 2
            }) {
                continue;
            }
            if window.len() >= RECENT {
                window.pop_front();
            }
            window.push_back(&item.artists);
            selected.push(item.clone());
        }
        selected
    }

    pub(super) fn artist_open(&self, item: &Candidate) -> bool {
        item.artists.iter().all(|artist| {
            self.tail
                .iter()
                .filter(|previous| previous.artists.contains(artist))
                .count()
                < 2
        })
    }
}

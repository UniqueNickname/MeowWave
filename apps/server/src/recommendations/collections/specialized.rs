//! Two owner-scoped snapshots with deliberately different evidence policies.
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::json;
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;
use crate::recommendations::pipeline::{self, Candidate, Limits, ScoringSource, DAY_MS};

use super::storage::{publication_inputs, publish, PreparedRun, RunItem};

const MIN_COSINE: f64 = 0.78;
#[derive(Clone, Copy)]
struct Selection {
    target: usize,
    limits: Limits,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Kind {
    Discovery,
    Forgotten,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Discovery => "discovery",
            Self::Forgotten => "forgotten",
        }
    }
}

#[derive(sqlx::FromRow)]
pub(super) struct Evidence {
    id: String,
    work_id: String,
    positive: bool,
    rejected: bool,
    plays: i64,
    last_play: Option<i64>,
}

impl Evidence {
    fn is_forgotten(&self, cutoff: i64, maximum_plays: i64) -> bool {
        self.positive
            && !self.rejected
            && self.plays <= maximum_plays
            && self.last_play.is_some_and(|last| last <= cutoff)
    }
}

pub(super) async fn evidence(
    db: &mut SqliteConnection,
    owner: &str,
    now: i64,
) -> Result<Vec<Evidence>, AuthFailure> {
    Ok(sqlx::query_as(include_str!("specialized_evidence.sql"))
        .bind(owner)
        .bind(now)
        .fetch_all(db)
        .await?)
}

// Resolve issued aliases and deduplicate by work. Use actual timestamps
// rather than interpreting a calendar date in the server's timezone.
async fn repeat_works(
    db: &mut SqliteConnection,
    owner: &str,
    kind: Kind,
    days: i64,
    now: i64,
) -> Result<HashSet<String>, AuthFailure> {
    if days == 0 {
        return Ok(HashSet::new());
    }
    Ok(sqlx::query_scalar(
        "WITH RECURSIVE issued(id) AS (
           SELECT recording_id FROM recommendation_issuances
           WHERE user_id=?1 AND mechanism=?2 AND day>=?3 AND issued_at BETWEEN ?4 AND ?5
           UNION SELECT r.merged_to FROM issued i JOIN recordings r ON r.id=i.id
             WHERE r.merged_to IS NOT NULL
         ) SELECT DISTINCT coalesce(r.work_id,r.id) FROM issued i
           JOIN recordings r ON r.id=i.id AND r.merged_to IS NULL",
    )
    .bind(owner)
    .bind(kind.name())
    .bind(pipeline::date_string(now - days * DAY_MS))
    .bind(now - days * DAY_MS)
    .bind(now)
    .fetch_all(db)
    .await?
    .into_iter()
    .collect())
}

fn configured(key: &str, min: i64, max: i64, fallback: i64) -> i64 {
    std::env::var(key)
        .ok()
        .and_then(|raw| raw.parse::<i64>().ok())
        .filter(|value| (min..=max).contains(value))
        .unwrap_or(fallback)
}

pub(super) async fn refresh(
    db: &mut SqliteConnection,
    owner: &str,
    slot: &str,
    kind: Kind,
    now: i64,
    revision: i64,
) -> Result<(), AuthFailure> {
    let forgotten_days = configured("MEOWWAVE_FORGOTTEN_MIN_AGE_DAYS", 14, 730, 45);
    let forgotten_plays = configured("MEOWWAVE_FORGOTTEN_MAX_PLAYS", 1, 30, 5);
    let (_, overrides) = crate::recommendations::settings::read(db).await?;
    let policy = overrides.unwrap_or_else(crate::recommendations::settings::Generation::defaults);
    let selection = Selection {
        target: usize::from(match kind {
            Kind::Discovery => policy.discovery_size,
            Kind::Forgotten => policy.forgotten_size,
        }),
        limits: Limits {
            artist: configured("MEOWWAVE_SPECIALIZED_MAX_PER_ARTIST", 1, 4, 2) as usize,
            release: 1,
            work: 1,
        },
    };
    let minimum =
        (configured("MEOWWAVE_SPECIALIZED_MIN_TRACKS", 3, 40, 8) as usize).min(selection.target);
    let repeat_days = configured("MEOWWAVE_SPECIALIZED_REPEAT_DAYS", 0, 180, 14);
    let (tracks, profile_version) = tokio::time::timeout(Duration::from_secs(14), async {
        let evidence = evidence(db, owner, now).await?;
        let repeats = repeat_works(db, owner, kind, repeat_days, now).await?;
        let profile: Option<i64> =
            sqlx::query_scalar("SELECT version FROM taste_profiles WHERE user_id=?")
                .bind(owner)
                .fetch_optional(&mut *db)
                .await?;
        let tracks = match kind {
            Kind::Discovery => discovery(db, owner, now, &evidence, &repeats, selection).await?,
            Kind::Forgotten => {
                forgotten(
                    db,
                    owner,
                    &evidence,
                    &repeats,
                    now - forgotten_days * DAY_MS,
                    forgotten_plays,
                    selection,
                )
                .await?
            }
        };
        Ok::<_, AuthFailure>((tracks, profile))
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)??;
    // No fallback or empty run overwrites the previous healthy publication.
    if tracks.len() < minimum {
        return Ok(());
    }
    let (policy, explanation) = match kind {
        Kind::Discovery => (
            json!({"minimum_cosine":MIN_COSINE,"minimum_tracks":minimum,"repeat_days":repeat_days,"limit":selection.target,"maximum_per_artist":selection.limits.artist}),
            "similar_and_new",
        ),
        Kind::Forgotten => (
            json!({"minimum_age_days":forgotten_days,"maximum_plays":forgotten_plays,"minimum_tracks":minimum,"repeat_days":repeat_days,"limit":selection.target,"maximum_per_artist":selection.limits.artist}),
            "saved_and_long_unplayed",
        ),
    };
    let runs = vec![PreparedRun {
        kind: kind.name(),
        slot: slot.into(),
        series_id: None,
        template_id: None,
        state: if tracks.len() < selection.target {
            "partial"
        } else {
            "ready"
        },
        profile_version,
        title_vars: Some(json!({"reason": explanation})),
        items: tracks.iter().map(RunItem::from).collect(),
        policy: Some(policy),
    }];
    let inputs = publication_inputs(db, &runs).await?;
    publish(db, owner, revision, now, runs, inputs).await
}

async fn discovery(
    db: &mut SqliteConnection,
    owner: &str,
    now: i64,
    evidence: &[Evidence],
    repeats: &HashSet<String>,
    selection: Selection,
) -> Result<Vec<Candidate>, AuthFailure> {
    let known_work: HashSet<_> = evidence.iter().map(|row| row.work_id.as_str()).collect();
    let excluded = evidence.iter().map(|row| row.id.as_str()).collect();
    let Some(groups) = pipeline::acoustic_references_excluding(db, owner, now, &excluded).await?
    else {
        return Ok(Vec::new());
    };
    let mut scores: HashMap<String, f64> = HashMap::new();
    let mut tracks = HashMap::new();
    for (reference, ids) in groups {
        let pool = pipeline::build_acoustic_pool(db, owner, now, reference, ids).await?;
        for track in &pool.candidates {
            let Some(cosine) = track.embedding_cosine.filter(|score| *score >= MIN_COSINE) else {
                continue;
            };
            if known_work.contains(track.work_id.as_str())
                || repeats.contains(&track.work_id)
                || track.familiar
                || !track.has_observed_audio()
                || pool.acoustic_penalty(track) >= 1.0
            {
                continue;
            }
            let Some(artist) = track.lead_artist.as_ref() else {
                continue;
            };
            // Acoustics remain the eligibility floor; an unfamiliar artist gets a small
            // boost without treating the lack of history as positive affinity.
            let novelty = 1.0
                - pool
                    .release_affinity(Some(artist))
                    .unwrap_or(0.0)
                    .clamp(0.0, 1.0);
            let score = cosine + 0.04 * novelty - 0.12 * pool.acoustic_penalty(track);
            if scores
                .get(&track.id)
                .is_none_or(|previous| score > *previous)
            {
                scores.insert(track.id.clone(), score);
                tracks.insert(track.id.clone(), track.clone());
            }
        }
    }
    Ok(pipeline::diversify_more(
        tracks.into_values().collect(),
        &scores,
        selection.target,
        selection.limits,
        &[],
    ))
}

async fn forgotten(
    db: &mut SqliteConnection,
    owner: &str,
    evidence: &[Evidence],
    repeats: &HashSet<String>,
    cutoff: i64,
    maximum_plays: i64,
    selection: Selection,
) -> Result<Vec<Candidate>, AuthFailure> {
    let blocked: HashSet<_> = evidence
        .iter()
        .filter(|row| row.rejected || row.last_play.is_some_and(|last| last > cutoff))
        .map(|row| row.work_id.as_str())
        .collect();
    let mut eligible: Vec<_> = evidence
        .iter()
        .filter(|row| {
            row.is_forgotten(cutoff, maximum_plays)
                && !blocked.contains(row.work_id.as_str())
                && !repeats.contains(&row.work_id)
        })
        .collect();
    eligible.sort_by_key(|row| (row.last_play, row.plays, &row.id));
    let ids: Vec<_> = eligible
        .iter()
        .take(600)
        .map(|row| row.id.clone())
        .collect();
    let mut tracks = pipeline::load_specialized_candidates(db, owner, &ids).await?;
    let scores = ids
        .into_iter()
        .enumerate()
        .map(|(i, id)| (id, 1.0 / (1 + i) as f64))
        .collect();
    for track in &mut tracks {
        track.scoring_source = ScoringSource::Metadata;
    }
    Ok(pipeline::diversify_more(
        tracks,
        &scores,
        selection.target,
        selection.limits,
        &[],
    ))
}

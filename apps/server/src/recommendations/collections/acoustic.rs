//! Publish immutable mixes from distinct, validated directions of one taste model.
use std::collections::{HashMap, HashSet};
use std::time::Duration;

use serde_json::json;
use sqlx::SqliteConnection;

use crate::auth::AuthFailure;
use crate::recommendations::pipeline::{self, Candidate, Limits, Pool};
use crate::recommendations::selection::{familiar_quota, interleave};

use super::storage::{publication_inputs, publish, PreparedRun, RunItem};

const MIN_TRACKS: usize = 8;
const MIN_COSINE: f64 = 0.78;

pub(super) async fn refresh(
    db: &mut SqliteConnection,
    owner: &str,
    slot: &str,
    now: i64,
    revision: i64,
) -> Result<(), AuthFailure> {
    let (_, overrides) = crate::recommendations::settings::read(db).await?;
    let policy = overrides.unwrap_or_else(crate::recommendations::settings::Generation::defaults);
    let (target, max_mixes, familiar_pct) = (
        usize::from(policy.acoustic_size),
        usize::from(policy.acoustic_count),
        usize::from(policy.acoustic_familiar_pct),
    );
    let history = pipeline::recent_issuances(db, owner, "acoustic", 7, now).await?;
    let mixes = tokio::time::timeout(Duration::from_secs(14), async {
        let Some(references) = pipeline::acoustic_references(db, owner, now).await? else {
            return Ok(None);
        };
        let mut reserved = HashSet::new();
        let mut mixes = Vec::new();
        for (reference, ids) in references.into_iter().take(max_mixes) {
            let series = uuid::Uuid::new_v5(
                &uuid::Uuid::NAMESPACE_URL,
                format!("meowwave/acoustic/{owner}/{}", reference.id).as_bytes(),
            )
            .to_string();
            let pool = pipeline::build_acoustic_pool(db, owner, now, reference, ids).await?;
            let chosen = select(&pool, &reserved, &history, now, target, familiar_pct);
            if chosen.len() >= MIN_TRACKS.min(target) {
                reserved.extend(chosen.iter().map(|track| track.work_id.clone()));
                mixes.push((series, pool.profile_version, chosen));
            }
        }
        Ok::<_, AuthFailure>(Some(mixes))
    })
    .await
    .map_err(|_| AuthFailure::Unavailable)??;

    let Some(mixes) = mixes else {
        // A fresh taste generation may not be ready yet. Keep prior results.
        return Ok(());
    };
    sqlx::query(
        "UPDATE recommendation_acoustic_series SET active_slot=NULL,active_revision=NULL
                 WHERE user_id=? AND active_slot IS NOT NULL",
    )
    .bind(owner)
    .execute(&mut *db)
    .await?;
    let mut runs = Vec::new();
    for (series, profile_version, tracks) in mixes {
        sqlx::query(
            "INSERT INTO recommendation_acoustic_series (user_id,id,label_number,active_slot,active_revision)
             VALUES (?1,?2,1+coalesce((SELECT max(label_number) FROM recommendation_acoustic_series
                WHERE user_id=?1),0),?3,?4) ON CONFLICT(user_id,id) DO UPDATE
                SET active_slot=excluded.active_slot,active_revision=excluded.active_revision",
        )
        .bind(owner)
        .bind(&series)
        .bind(slot)
        .bind(revision)
        .execute(&mut *db)
        .await?;
        let number: i64 = sqlx::query_scalar(
            "SELECT label_number FROM recommendation_acoustic_series WHERE user_id=? AND id=?",
        )
        .bind(owner)
        .bind(&series)
        .fetch_one(&mut *db)
        .await?;
        let known = tracks.iter().filter(|track| track.familiar).count();
        runs.push(PreparedRun {
            kind: "acoustic",
            slot: slot.into(),
            series_id: Some(series),
            template_id: None,
            title_vars: Some(json!({"mix_number": number, "familiar_count": known, "new_count": tracks.len() - known})),
            state: if tracks.len() == target { "ready" } else { "partial" },
            profile_version,
            items: tracks.iter().map(RunItem::from).collect(),
            policy: Some(json!({"familiar_pct": familiar_pct, "target_size": target, "max_mixes": max_mixes, "minimum_cosine": MIN_COSINE})),
        });
    }
    let inputs = publication_inputs(db, &runs).await?;
    publish(db, owner, revision, now, runs, inputs).await
}

fn select(
    pool: &Pool,
    reserved_work: &HashSet<String>,
    cooldown: &HashSet<String>,
    now: i64,
    target: usize,
    familiar_pct: usize,
) -> Vec<Candidate> {
    let mut scores = HashMap::new();
    let candidates: Vec<_> = pool
        .candidates
        .iter()
        .filter(|track| {
            let Some(cosine) = track.embedding_cosine.filter(|score| *score >= MIN_COSINE) else {
                return false;
            };
            if reserved_work.contains(&track.work_id) || pool.acoustic_penalty(track) >= 1.0 {
                return false;
            }
            let past = if cooldown.contains(&track.id) {
                0.07
            } else {
                0.0
            };
            scores.insert(
                track.id.clone(),
                cosine + 0.04 * pool.acoustic_novelty(track, now)
                    - 0.12 * pool.acoustic_penalty(track)
                    - past,
            );
            true
        })
        .cloned()
        .collect();
    let limits = Limits {
        artist: 2,
        release: 1,
        work: 1,
    };
    let requested = familiar_quota(target, familiar_pct);
    let mut chosen = Vec::new();
    for (familiar, quota) in [(true, requested), (false, target - requested)] {
        chosen.extend(pipeline::diversify_more(
            candidates
                .iter()
                .filter(|track| track.familiar == familiar)
                .cloned()
                .collect(),
            &scores,
            quota,
            limits,
            &chosen,
        ));
    }
    chosen.extend(pipeline::diversify_more(
        candidates,
        &scores,
        target - chosen.len(),
        limits,
        &chosen,
    ));
    let (known, fresh) = chosen.into_iter().partition(|track| track.familiar);
    interleave(known, fresh, 100 - familiar_pct)
}

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::storage::insert_run;
use crate::recommendations::config::{PER_ARTIST, PER_RELEASE, PER_WORK, WEEKLY_WINDOW_DAYS};
use crate::recommendations::pipeline;
use crate::recommendations::selection::score_map;
use crate::recommendations::{Boost, Candidate};
use sqlx::SqliteConnection;
use std::collections::BTreeMap;

pub(crate) async fn publish_weekly(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let from = pipeline::date_string(now - WEEKLY_WINDOW_DAYS * pipeline::DAY_MS);
    let to = pipeline::date_string(now);
    let scores = score_map(
        pool,
        &pool.candidates,
        &account.user_id,
        slot,
        now,
        Boost::default(),
    );
    // Одна ведущая запись на релиз: максимальный вес среди его записей.
    let mut best: BTreeMap<String, Candidate> = BTreeMap::new();
    for candidate in &pool.candidates {
        let Some(date) = candidate.first_date.as_deref() else {
            continue;
        };
        if date < from.as_str() || date > to.as_str() {
            continue;
        }
        let Some(release) = candidate.release_id.clone() else {
            continue;
        };
        let keep = best.get(&release).is_some_and(|existing| {
            scores.get(&existing.id).copied().unwrap_or(0.0)
                >= scores.get(&candidate.id).copied().unwrap_or(0.0)
        });
        if !keep {
            best.insert(release, candidate.clone());
        }
    }
    let selected = pipeline::diversify(
        best.into_values().collect(),
        &scores,
        pipeline::WEEKLY_TARGET,
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        None,
        pool,
    );
    let state = if selected.len() >= pipeline::WEEKLY_TARGET {
        "ready"
    } else if selected.is_empty() {
        "stale"
    } else {
        "partial"
    };
    insert_run(
        transaction,
        account,
        pool,
        "weekly_releases",
        slot,
        None,
        None,
        state,
        &selected,
        now,
    )
    .await
}

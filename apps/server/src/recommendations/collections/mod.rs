mod daily;
mod handlers;
mod save;
mod storage;
mod thematic;
mod weekly;

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::daily::publish_daily;
use crate::recommendations::collections::storage::{daily_due, has_run};
use crate::recommendations::collections::thematic::publish_thematic;
use crate::recommendations::collections::weekly::publish_weekly;
use crate::recommendations::models::CollectionKind;
use crate::recommendations::pipeline;
use crate::recommendations::slots::current_slots;
pub(crate) use handlers::{list_collection_items, list_collections, read_collection_metadata};
pub(crate) use save::save_collection;
use sqlx::SqliteConnection;
use std::collections::HashSet;

// Ленивая публикация снимков текущего слота: существующие снимки не перезаписываются.
pub(crate) async fn ensure_runs(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: Option<CollectionKind>,
    now: i64,
) -> Result<(), AuthFailure> {
    ensure_runs_with_mode(transaction, account, kind, now, false).await
}

pub(crate) async fn ensure_scheduled_runs(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: CollectionKind,
    now: i64,
) -> Result<(), AuthFailure> {
    ensure_runs_with_mode(transaction, account, Some(kind), now, true).await
}

async fn ensure_runs_with_mode(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: Option<CollectionKind>,
    now: i64,
    scheduled: bool,
) -> Result<(), AuthFailure> {
    let user = &account.user_id;
    let slots = current_slots(transaction, now).await?;
    let daily = slots.daily;
    let weekly = slots.weekly;
    let thematic = slots.thematic;
    let ready: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_readiness
         WHERE id=?1 AND (has_signals OR created_at <= ?2))",
    )
    .bind(user)
    .bind(now - 86_400_000)
    .fetch_one(&mut *transaction)
    .await?;
    let need_daily = ready
        && kind.is_none_or(|kind| matches!(kind, CollectionKind::DailyMix))
        && daily_due(transaction, user, "daily_mix", &daily, now, scheduled).await?;
    let need_weekly = ready
        && kind.is_none_or(|kind| matches!(kind, CollectionKind::WeeklyReleases))
        && daily_due(
            transaction,
            user,
            "weekly_releases",
            &weekly,
            now,
            scheduled,
        )
        .await?;
    let mut missing_templates = Vec::new();
    let mut published = 0usize;
    if ready && kind.is_none_or(|kind| matches!(kind, CollectionKind::Thematic)) {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM recommendation_runs
             WHERE user_id = ? AND kind = 'thematic' AND slot = ?",
        )
        .bind(user)
        .bind(&thematic)
        .fetch_one(&mut *transaction)
        .await?;
        published = usize::try_from(count).map_err(|_| AuthFailure::Unavailable)?;
        if published < pipeline::TEMPLATE_LIMIT {
            for template in pipeline::templates(&mut *transaction).await? {
                if !has_run(transaction, user, "thematic", &thematic, Some(&template.id)).await? {
                    missing_templates.push(template);
                }
            }
        }
    }
    if !need_daily && !need_weekly && missing_templates.is_empty() {
        return Ok(());
    }
    // Prepare both pools before publishing anything in this transaction.
    let daily_pool = if need_daily || need_weekly {
        Some(pipeline::build_pool(transaction, user, None, now, &HashSet::new()).await?)
    } else {
        None
    };
    let thematic_pool = if missing_templates.is_empty() {
        None
    } else {
        Some(pipeline::build_thematic_pool(transaction, user, now, &missing_templates).await?)
    };
    if let Some(pool) = daily_pool.as_ref() {
        if need_daily {
            publish_daily(transaction, account, pool, &daily, now).await?;
        }
        if need_weekly {
            publish_weekly(transaction, account, pool, &weekly, now).await?;
        }
    }
    let Some(pool) = thematic_pool else {
        return Ok(());
    };
    let calibration = pipeline::Calibration::measure(&pool.candidates, None);
    let mut ranked = missing_templates
        .into_iter()
        .filter_map(|template| {
            let matching: Vec<_> = pool
                .candidates
                .iter()
                .filter(|candidate| pipeline::matches(&template.predicate, candidate))
                .collect();
            if matching.len() < template.min_candidates {
                return None;
            }
            let affinity = matching
                .iter()
                .map(|candidate| {
                    pool.personal_score(
                        candidate,
                        now,
                        pipeline::PersonalPolicy::Theme,
                        &calibration,
                    )
                })
                .sum::<f64>()
                / matching.len() as f64;
            let coverage = (matching.len() as f64 / template.size as f64).min(1.0);
            let novelty = matching
                .iter()
                .filter(|candidate| !candidate.familiar)
                .count() as f64
                / matching.len() as f64;
            let score = 0.6 * affinity + 0.25 * coverage + 0.15 * novelty;
            Some((template, score))
        })
        .collect::<Vec<_>>();
    ranked.sort_by(|(a, left), (b, right)| right.total_cmp(left).then_with(|| a.id.cmp(&b.id)));
    for (template, _) in ranked {
        if published >= pipeline::TEMPLATE_LIMIT {
            break;
        }
        if publish_thematic(transaction, account, &pool, &thematic, now, &template).await? {
            published += 1;
        }
    }
    Ok(())
}

mod acoustic;
mod daily;
mod handlers;
mod save;
mod specialized;
pub(super) mod storage;
mod thematic;
mod weekly;

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::daily::prepare_daily;
use crate::recommendations::collections::storage::{
    daily_due, has_run, publication_inputs, publish, PreparedRun,
};
use crate::recommendations::collections::thematic::{
    current_themes, prepare_thematic, ThemeInput, ThemeOutcome,
};
use crate::recommendations::collections::weekly::prepare_weekly;
use crate::recommendations::config::ThemeOptions;
use crate::recommendations::models::CollectionKind;
use crate::recommendations::pipeline;
use crate::recommendations::slots::{current_slots, Slots};
pub(crate) use handlers::{list_collection_items, list_collections, read_collection_metadata};
pub(crate) use save::{save_collection, save_radio};
use sqlx::SqliteConnection;
use std::collections::{HashMap, HashSet};

// Ленивая публикация снимков текущего слота: существующие снимки не перезаписываются.
pub(crate) async fn ensure_runs(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: Option<CollectionKind>,
    now: i64,
) -> Result<(), AuthFailure> {
    ensure_runs_with_mode(transaction, account, kind, now, false, 1).await
}

pub(crate) async fn ensure_scheduled_runs(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: CollectionKind,
    now: i64,
    revision: i64,
) -> Result<(), AuthFailure> {
    ensure_runs_with_mode(transaction, account, Some(kind), now, true, revision).await
}

async fn ensure_runs_with_mode(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: Option<CollectionKind>,
    now: i64,
    scheduled: bool,
    revision: i64,
) -> Result<(), AuthFailure> {
    let user = &account.user_id;
    let slots = current_slots(transaction, now).await?;
    if matches!(kind, Some(CollectionKind::Acoustic)) {
        return if scheduled {
            acoustic::refresh(transaction, user, &slots.acoustic, now, revision).await
        } else {
            // The Home request must never scan embeddings on the foreground.
            Ok(())
        };
    }
    if let Some((kind, slot)) = match kind {
        Some(CollectionKind::Discovery) => Some((specialized::Kind::Discovery, &slots.discovery)),
        Some(CollectionKind::Forgotten) => Some((specialized::Kind::Forgotten, &slots.forgotten)),
        _ => None,
    } {
        return if scheduled {
            specialized::refresh(transaction, user, slot, kind, now, revision).await
        } else {
            Ok(())
        };
    }
    let prepared =
        prepare_standard(transaction, account, kind, slots, now, scheduled, revision).await?;
    prepared.publish(transaction, user, revision, now).await
}

struct PreparedPayload {
    runs: Vec<PreparedRun>,
    inputs: (i64, serde_json::Value),
}

pub(crate) struct PreparedStandard {
    payload: Option<PreparedPayload>,
    settings_revision: i64,
    pub(crate) theme_summary: Option<ThemeSummary>,
}

#[derive(Default, serde::Serialize)]
pub(crate) struct ThemeSummary {
    evaluated: usize,
    published: usize,
    insufficient_evidence: usize,
    insufficient_after_diversity: usize,
    overlap: usize,
    theme_limit: usize,
}

impl PreparedStandard {
    pub(crate) async fn publish_detached(
        self,
        transaction: &mut SqliteConnection,
        user: &str,
        revision: i64,
        now: i64,
    ) -> Result<(), AuthFailure> {
        if let Some(payload) = &self.payload {
            let (latest, _) = crate::recommendations::settings::read(transaction).await?;
            if latest != self.settings_revision
                || !storage::still_eligible(transaction, user, &payload.runs).await?
            {
                return Err(AuthFailure::SyncConflict);
            }
        }
        self.publish(transaction, user, revision, now).await
    }

    async fn publish(
        self,
        transaction: &mut SqliteConnection,
        user: &str,
        revision: i64,
        now: i64,
    ) -> Result<(), AuthFailure> {
        if let Some(PreparedPayload { runs, inputs }) = self.payload {
            publish(transaction, user, revision, now, runs, inputs).await?;
        }
        Ok(())
    }
}

pub(crate) async fn prepare_scheduled_standard(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: CollectionKind,
    now: i64,
    revision: i64,
) -> Result<PreparedStandard, AuthFailure> {
    let slots = current_slots(transaction, now).await?;
    prepare_standard(transaction, account, Some(kind), slots, now, true, revision).await
}

async fn prepare_standard(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: Option<CollectionKind>,
    slots: Slots,
    now: i64,
    scheduled: bool,
    revision: i64,
) -> Result<PreparedStandard, AuthFailure> {
    let user = &account.user_id;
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
    let rerun = revision > 1;
    let need_daily = ready
        && kind.is_none_or(|kind| matches!(kind, CollectionKind::DailyMix))
        && (rerun || daily_due(transaction, user, "daily_mix", &daily, now, scheduled).await?);
    let need_weekly = ready
        && kind.is_none_or(|kind| matches!(kind, CollectionKind::WeeklyReleases))
        && (rerun
            || daily_due(
                transaction,
                user,
                "weekly_releases",
                &weekly,
                now,
                scheduled,
            )
            .await?);
    let (settings_revision, overrides) =
        crate::recommendations::settings::read(transaction).await?;
    let mut theme_options = ThemeOptions::configured();
    if let Some(policy) = overrides {
        theme_options.count = usize::from(policy.thematic_count);
        theme_options.size = usize::from(policy.thematic_size);
    }
    let mut missing_templates = Vec::new();
    let mut published = 0usize;
    if ready && kind.is_none_or(|kind| matches!(kind, CollectionKind::Thematic)) {
        let count: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM recommendation_current_runs
             WHERE user_id = ? AND kind = 'thematic' AND slot = ?",
        )
        .bind(user)
        .bind(&thematic)
        .fetch_one(&mut *transaction)
        .await?;
        if !rerun {
            published = usize::try_from(count).map_err(|_| AuthFailure::Unavailable)?;
        }
        if published < theme_options.count {
            for mut template in pipeline::templates(&mut *transaction).await? {
                template.size = template.size.min(theme_options.size);
                template.min_candidates = theme_options
                    .minimum
                    .unwrap_or(template.min_candidates)
                    .min(template.size);
                if rerun
                    || !has_run(transaction, user, "thematic", &thematic, Some(&template.id))
                        .await?
                {
                    missing_templates.push(template);
                }
            }
        }
    }
    if !need_daily && !need_weekly && missing_templates.is_empty() {
        return Ok(PreparedStandard {
            payload: None,
            settings_revision,
            theme_summary: None,
        });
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
    let mut prepared = Vec::new();
    if let Some(pool) = daily_pool.as_ref() {
        if need_daily {
            prepared.extend(prepare_daily(transaction, account, pool, &daily, now).await?);
        }
        if need_weekly {
            prepared.extend(prepare_weekly(transaction, account, pool, &weekly).await?);
        }
    }
    let mut theme_summary = None;
    if let Some(pool) = thematic_pool.as_ref() {
        let mut summary = ThemeSummary {
            evaluated: missing_templates.len(),
            ..Default::default()
        };
        let (_, tuning) = super::tuning::read(transaction).await?;
        let calibration = pipeline::Calibration::measure(&pool.candidates, None);
        let measured = if missing_templates
            .iter()
            .any(|t| t.predicate.measurement.is_some())
        {
            super::generation::thematic_measurements(
                transaction,
                pool.candidates.iter().map(|c| c.id.as_str()),
            )
            .await
        } else {
            HashMap::new()
        };
        let mut ranked = missing_templates
            .into_iter()
            .filter_map(|template| {
                let input = ThemeInput::collect(template, pool, &measured);
                let matching = &input.matching;
                if matching.len() < input.template.min_candidates {
                    input.report(0, "insufficient_evidence");
                    summary.insufficient_evidence += 1;
                    return None;
                }
                let affinity = matching
                    .iter()
                    .map(|candidate| {
                        pool.personal_score(
                            candidate,
                            now,
                            pipeline::PersonalPolicy::Theme(tuning.thematic),
                            &calibration,
                        )
                    })
                    .sum::<f64>()
                    / matching.len() as f64;
                let coverage = (matching.len() as f64 / input.template.size as f64).min(1.0);
                let novelty = matching
                    .iter()
                    .filter(|candidate| !candidate.familiar)
                    .count() as f64
                    / matching.len() as f64;
                let score = 0.6 * affinity + 0.25 * coverage + 0.15 * novelty;
                Some((input, score))
            })
            .collect::<Vec<_>>();
        ranked.sort_by(|(a, left), (b, right)| {
            right
                .total_cmp(left)
                .then_with(|| a.template.id.cmp(&b.template.id))
        });
        let mut reserved = if rerun {
            HashMap::new()
        } else {
            current_themes(transaction, user, &thematic).await?
        };
        for (input, _) in ranked {
            if published >= theme_options.count {
                input.report(0, "theme_limit");
                summary.theme_limit += 1;
                continue;
            }
            match prepare_thematic(
                transaction,
                account,
                pool,
                &thematic,
                now,
                &input,
                &reserved,
            )
            .await?
            {
                ThemeOutcome::Published(run) => {
                    published += 1;
                    summary.published += 1;
                    reserved.insert(
                        input.template.id,
                        run.items
                            .iter()
                            .map(|item| item.recording_id.clone())
                            .collect(),
                    );
                    prepared.push(*run);
                }
                ThemeOutcome::InsufficientAfterDiversity => {
                    summary.insufficient_after_diversity += 1
                }
                ThemeOutcome::Overlap => summary.overlap += 1,
            }
        }
        theme_summary = Some(summary);
    }
    let payload = if prepared.is_empty() {
        None
    } else {
        let inputs = publication_inputs(transaction, &prepared).await?;
        Some(PreparedPayload {
            runs: prepared,
            inputs,
        })
    };
    Ok(PreparedStandard {
        payload,
        settings_revision,
        theme_summary,
    })
}

#[cfg(test)]
mod specialized_tests;

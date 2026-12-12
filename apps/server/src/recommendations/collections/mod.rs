mod daily;
mod handlers;
mod storage;
mod thematic;
mod weekly;

use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::collections::daily::publish_daily;
use crate::recommendations::collections::storage::has_run;
use crate::recommendations::collections::thematic::publish_thematic;
use crate::recommendations::collections::weekly::publish_weekly;
use crate::recommendations::models::CollectionKind;
use crate::recommendations::pipeline;
use crate::recommendations::slots::current_slots;
pub(crate) use handlers::{list_collection_items, list_collections};
use sqlx::SqliteConnection;

// Ленивая публикация снимков текущего слота: существующие снимки не перезаписываются.
pub(crate) async fn ensure_runs(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: Option<CollectionKind>,
    now: i64,
) -> Result<(), AuthFailure> {
    let user = &account.user_id;
    let slots = current_slots(transaction, now).await?;
    let daily = slots.daily;
    let weekly = slots.weekly;
    let need_daily = kind.is_none_or(|kind| matches!(kind, CollectionKind::DailyMix))
        && !has_run(transaction, user, "daily_mix", &daily, None).await?;
    let need_weekly = kind.is_none_or(|kind| matches!(kind, CollectionKind::WeeklyReleases))
        && !weekly::current_run(transaction, user, &weekly).await?;
    let mut missing_templates = Vec::new();
    if kind.is_none_or(|kind| matches!(kind, CollectionKind::Thematic)) {
        for template in pipeline::templates(&mut *transaction).await? {
            if !has_run(transaction, user, "thematic", &daily, Some(&template.id)).await? {
                missing_templates.push(template);
            }
        }
    }
    if !need_daily && !need_weekly && missing_templates.is_empty() {
        return Ok(());
    }
    let pool = pipeline::build_pool(transaction, user, None, now).await?;
    if need_daily {
        publish_daily(transaction, account, &pool, &daily, now).await?;
    }
    if need_weekly {
        sqlx::query("DELETE FROM recommendation_runs WHERE user_id = ? AND kind = 'weekly_releases' AND slot = ?")
            .bind(user).bind(&weekly).execute(&mut *transaction).await?;
        publish_weekly(transaction, account, &pool, &weekly, now).await?;
    }
    let mut published = 0usize;
    for template in missing_templates {
        if published >= pipeline::TEMPLATE_LIMIT {
            break;
        }
        if publish_thematic(transaction, account, &pool, &daily, now, &template).await? {
            published += 1;
        }
    }
    Ok(())
}

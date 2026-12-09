// Исполнение задач снимков рекомендаций и семян радио (docs/SCHEDULER.md):
// обработчик подтверждает аренду, закрывает устаревший слот как superseded
// и публикует снимок текущего слота ленивой публикацией recommendations.

use sqlx::SqlitePool;
use uuid::Uuid;

use crate::auth::ActiveAccount;
use crate::recommendations::{daily_slot, slot_hour_ms, weekly_slot, CollectionKind};

use super::{clock, queue, queue::Claimed};

pub(super) async fn process(database: &SqlitePool, job: &Claimed) -> Result<(), sqlx::Error> {
    let mut transaction = database.begin_with("BEGIN IMMEDIATE").await?;
    let now = clock()?;
    let owns_lease = queue::owns_lease(&mut transaction, job, now).await?;
    if !owns_lease {
        return transaction.commit().await;
    }

    if job.kind == "radio_seeds" {
        // Семена радио живут дневным слотом, как daily_mix: пропущенный слот
        // не выполняется задним числом (docs/SCHEDULER.md).
        let hour_ms = slot_hour_ms(&mut transaction).await?;
        if daily_slot(now, hour_ms) != job.slot {
            queue::supersede(&mut transaction, job).await?;
            return transaction.commit().await;
        }
        crate::recommendations::refresh_radio_seeds(&mut transaction, &job.scope, now)
            .await
            .map_err(|_| sqlx::Error::Protocol("Radio seeds refresh failed".into()))?;
        queue::complete(&mut transaction, job, now).await?;
        return transaction.commit().await;
    }

    let kind: CollectionKind = job
        .kind
        .parse()
        .map_err(|_| sqlx::Error::Protocol("Unknown snapshot kind".into()))?;
    let hour_ms = slot_hour_ms(&mut transaction).await?;
    let current = match kind {
        CollectionKind::WeeklyReleases => weekly_slot(now, hour_ms),
        _ => daily_slot(now, hour_ms),
    };
    if current != job.slot {
        // Пропущенный слот не публикуется задним числом (docs/SCHEDULER.md).
        queue::supersede(&mut transaction, job).await?;
        return transaction.commit().await;
    }

    let account = ActiveAccount {
        user_id: job.scope.clone(),
        device_id: Uuid::nil().to_string(),
        role: "user".to_owned(),
    };
    crate::recommendations::ensure_runs(&mut transaction, &account, Some(kind), now)
        .await
        .map_err(|_| sqlx::Error::Protocol("Snapshot publish failed".into()))?;
    queue::complete(&mut transaction, job, now).await?;
    transaction.commit().await
}

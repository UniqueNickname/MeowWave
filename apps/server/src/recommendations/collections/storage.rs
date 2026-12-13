use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::pipeline::{self, ScoringSource};
use crate::recommendations::{Candidate, CONFIG_VERSION};
use serde_json::Value;
use sqlx::SqliteConnection;
use uuid::Uuid;

pub(super) struct RunItem<'a> {
    pub(super) recording_id: &'a str,
    pub(super) release_id: Option<&'a str>,
    pub(super) home_position: Option<i64>,
    pub(super) scoring_source: &'a ScoringSource,
}

impl<'a> From<&'a Candidate> for RunItem<'a> {
    fn from(candidate: &'a Candidate) -> Self {
        Self {
            recording_id: &candidate.id,
            release_id: candidate.release_id.as_deref(),
            home_position: None,
            scoring_source: &candidate.scoring_source,
        }
    }
}

pub(crate) async fn has_run(
    transaction: &mut SqliteConnection,
    user: &str,
    kind: &str,
    slot: &str,
    template_id: Option<&str>,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs
         WHERE user_id = ? AND kind = ? AND slot = ? AND template_id IS ?)",
    )
    .bind(user)
    .bind(kind)
    .bind(slot)
    .bind(template_id)
    .fetch_one(&mut *transaction)
    .await?)
}

// A published slot is immutable, including an empty snapshot. On ordinary
// reads/catch-up, a new slot also needs more than 24h since the last publication.
// An admitted scheduled job can publish at the configured local boundary.
pub(super) async fn daily_due(
    db: &mut SqliteConnection,
    user: &str,
    kind: &str,
    slot: &str,
    now: i64,
    scheduled: bool,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM recommendation_runs
         WHERE user_id=?1 AND kind=?2
           AND (slot>=?3 OR (NOT ?4 AND published_at>=?5)))
         AND NOT EXISTS(SELECT 1 FROM jobs
         WHERE scope=?1 AND kind=?2 AND slot=?3 AND status='succeeded')",
    )
    .bind(user)
    .bind(kind)
    .bind(slot)
    .bind(scheduled)
    .bind(now - pipeline::DAY_MS)
    .fetch_one(db)
    .await?)
}

#[allow(clippy::too_many_arguments)]
pub(crate) async fn insert_run(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    kind: &str,
    slot: &str,
    template_id: Option<&str>,
    title_vars: Option<Value>,
    state: &str,
    items: &[RunItem<'_>],
    now: i64,
) -> Result<(), AuthFailure> {
    // Детерминированный id снимка: повторная публикация того же слота — та же строка.
    let seed_key = format!(
        "meowwave/collection/{}/{}/{}/{}",
        account.user_id,
        kind,
        slot,
        template_id.unwrap_or("")
    );
    let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, seed_key.as_bytes()).to_string();
    let inserted = sqlx::query(
        "INSERT INTO recommendation_runs
           (id, user_id, kind, slot, template_id, config_version, state, profile_version, title_vars, published_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&id)
    .bind(&account.user_id)
    .bind(kind)
    .bind(slot)
    .bind(template_id)
    .bind(CONFIG_VERSION)
    .bind(state)
    .bind(pool.profile_version)
    .bind(title_vars.map(|value| value.to_string()))
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }
    for (position, item) in items.iter().enumerate() {
        sqlx::query(
            "INSERT INTO recommendation_run_items (run_id, position, recording_id, release_id, home_position, scoring_source)
             VALUES (?, ?, ?, ?, ?, ?)",
        )
        .bind(&id)
        .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
        .bind(item.recording_id)
        .bind(item.release_id)
        .bind(item.home_position)
        .bind(serde_json::to_string(item.scoring_source).map_err(|_| AuthFailure::Unavailable)?)
        .execute(&mut *transaction)
        .await?;
    }
    record_issuances(
        transaction,
        &account.user_id,
        kind,
        &items
            .iter()
            .map(|item| item.recording_id)
            .collect::<Vec<_>>(),
        now,
    )
    .await
}

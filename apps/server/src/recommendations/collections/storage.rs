use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::issuances::record_issuances;
use crate::recommendations::pipeline;
use crate::recommendations::{Candidate, CONFIG_VERSION};
use serde_json::Value;
use sqlx::SqliteConnection;
use uuid::Uuid;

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
    items: &[Candidate],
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
            "INSERT INTO recommendation_run_items (run_id, position, recording_id) VALUES (?, ?, ?)",
        )
        .bind(&id)
        .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
        .bind(&item.id)
        .execute(&mut *transaction)
        .await?;
    }
    record_issuances(transaction, &account.user_id, kind, items, now).await
}

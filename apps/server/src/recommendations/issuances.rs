// Учёт истории выдач между днями: каждая выдача механизма (снимок, батч волны
// или радио) фиксируется на сутки; выдача не равна прослушиванию (MY_WAVE.md).
// Строки старше окна хранения удаляются той же транзакцией.

use super::config::ISSUANCE_RETENTION_DAYS;
use super::pipeline;
use super::Candidate;
use crate::auth::AuthFailure;
use sqlx::SqliteConnection;

pub(crate) async fn record_issuances(
    transaction: &mut SqliteConnection,
    user: &str,
    mechanism: &str,
    items: &[Candidate],
    now: i64,
) -> Result<(), AuthFailure> {
    let day = pipeline::date_string(now);
    for item in items {
        sqlx::query(
            "INSERT INTO recommendation_issuances (user_id, mechanism, day, recording_id, issued_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (user_id, mechanism, day, recording_id) DO NOTHING",
        )
        .bind(user)
        .bind(mechanism)
        .bind(&day)
        .bind(&item.id)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
    }
    let floor = pipeline::date_string(now - ISSUANCE_RETENTION_DAYS * pipeline::DAY_MS);
    sqlx::query("DELETE FROM recommendation_issuances WHERE user_id = ? AND day < ?")
        .bind(user)
        .bind(floor)
        .execute(&mut *transaction)
        .await?;
    Ok(())
}

// Учёт истории выдач между днями: каждая выдача механизма (снимок, батч волны
// или радио) фиксируется на сутки; выдача не равна прослушиванию (MY_WAVE.md).
// Строки старше окна хранения удаляются той же транзакцией.

use super::config::ISSUANCE_RETENTION_DAYS;
use super::pipeline;
use crate::auth::AuthFailure;
use sqlx::SqliteConnection;

pub(crate) async fn record_issuances(
    transaction: &mut SqliteConnection,
    user: &str,
    mechanism: &str,
    recordings: &[&str],
    now: i64,
) -> Result<(), AuthFailure> {
    let day = pipeline::date_string(now);
    if !recordings.is_empty() {
        let ids = serde_json::to_string(recordings).map_err(|_| AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO recommendation_issuances (user_id, mechanism, day, recording_id, issued_at)
             SELECT ?1,?2,?3,value,?5 FROM json_each(?4) WHERE true
             ON CONFLICT (user_id, mechanism, day, recording_id) DO NOTHING",
        )
        .bind(user)
        .bind(mechanism)
        .bind(&day)
        .bind(ids)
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

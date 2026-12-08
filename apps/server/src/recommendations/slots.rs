// Слот публикации — календарные сутки после порога из `schedule_config`
// (начально 05:00 UTC); недельная подборка привязана к понедельнику того же
// окна. До подключения базы часовых поясов порог действует в UTC.

use super::config::SLOT_HOUR_MS;
use super::pipeline;
use sqlx::SqliteConnection;

pub(crate) async fn slot_hour_ms(transaction: &mut SqliteConnection) -> Result<i64, sqlx::Error> {
    let value: Option<String> =
        sqlx::query_scalar("SELECT daily_local_time FROM schedule_config WHERE id = 1")
            .fetch_optional(&mut *transaction)
            .await?;
    Ok(value
        .as_deref()
        .and_then(parse_hhmm_ms)
        .unwrap_or(SLOT_HOUR_MS))
}

fn parse_hhmm_ms(value: &str) -> Option<i64> {
    let (hours, minutes) = value.split_once(':')?;
    let hours: u32 = hours.parse().ok()?;
    let minutes: u32 = minutes.parse().ok()?;
    if hours > 23 || minutes > 59 {
        return None;
    }
    i64::from(hours * 3_600_000 + minutes * 60_000).into()
}

pub(crate) fn daily_slot(now: i64, hour_ms: i64) -> String {
    pipeline::date_string(now - hour_ms)
}

pub(crate) fn weekly_slot(now: i64, hour_ms: i64) -> String {
    let days = (now - hour_ms).div_euclid(pipeline::DAY_MS);
    let monday = days - days.rem_euclid(7);
    pipeline::date_string(monday * pipeline::DAY_MS)
}

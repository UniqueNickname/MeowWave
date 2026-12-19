//! Calendar slots use civil dates, not rolling multiples of 24 hours.
use jiff::{
    civil::{Date, Time},
    tz::TimeZone,
    Timestamp, Unit,
};
use sqlx::SqliteConnection;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Slot {
    pub(crate) date: String,
    pub(crate) starts: i64,
    pub(crate) next: i64,
}

pub(crate) struct Calendar {
    pub(crate) enabled: bool,
    pub(crate) automatic_after: i64,
    pub(crate) slot: Slot,
}

#[derive(sqlx::FromRow)]
struct Rule {
    enabled: bool,
    interval_days: i32,
    anchor: String,
    automatic_after: i64,
    timezone: Option<String>,
    local_time: Option<String>,
}

pub(crate) async fn server_clock(
    db: &mut SqliteConnection,
) -> Result<(TimeZone, String), sqlx::Error> {
    let (configured, time, version): (String, String, i64) =
        sqlx::query_as("SELECT timezone,daily_local_time,version FROM schedule_config WHERE id=1")
            .fetch_one(db)
            .await?;
    let system = if version == 1 && configured == "UTC" {
        TimeZone::try_system().ok()
    } else {
        None
    };
    Ok((effective_zone(&configured, version, system.as_ref()), time))
}

fn effective_zone(configured: &str, version: i64, system: Option<&TimeZone>) -> TimeZone {
    // The untouched migration row is a placeholder. An explicitly saved UTC
    // (version > 1) is a valid override just like any other IANA zone.
    if version == 1 && configured == "UTC" {
        return system
            .and_then(TimeZone::iana_name)
            .and_then(|name| TimeZone::get(name).ok())
            .unwrap_or(TimeZone::UTC);
    }
    TimeZone::get(configured).unwrap_or(TimeZone::UTC)
}

pub(crate) async fn mechanism(
    db: &mut SqliteConnection,
    kind: &str,
    now: i64,
) -> Result<Calendar, sqlx::Error> {
    let (server_zone, server_time) = server_clock(db).await?;
    let rule: Rule = sqlx::query_as(
        "SELECT enabled,interval_days,anchor,timezone,local_time,automatic_after
         FROM recommendation_schedules WHERE kind=?",
    )
    .bind(kind)
    .fetch_one(db)
    .await?;
    let invalid = |_: jiff::Error| sqlx::Error::Protocol("Invalid recommendation calendar".into());
    // Older server settings did not validate every zone against IANA.
    // Keep that fallback for inherited settings, but reject bad overrides.
    let zone = match rule.timezone {
        Some(zone) => TimeZone::get(&zone).map_err(invalid)?,
        None => server_zone,
    };
    let time = match rule.local_time {
        Some(time) => time.parse().map_err(invalid)?,
        None => server_time.parse().unwrap_or(Time::constant(5, 0, 0, 0)),
    };
    let anchor = rule.anchor.parse().map_err(invalid)?;
    let slot = calculate(now, &zone, time, anchor, rule.interval_days).map_err(invalid)?;
    Ok(Calendar {
        enabled: rule.enabled,
        automatic_after: rule.automatic_after,
        slot,
    })
}

fn calculate(
    now: i64,
    zone: &TimeZone,
    time: Time,
    anchor: Date,
    days: i32,
) -> Result<Slot, jiff::Error> {
    let now = Timestamp::from_millisecond(now)?;
    let today = zone.to_datetime(now).date();
    let offset = anchor
        .until((Unit::Day, today))?
        .get_days()
        .rem_euclid(days);
    let mut date = today.checked_sub(jiff::Span::new().days(offset))?;
    let mut starts = zone.to_timestamp(date.to_datetime(time))?;
    // Compatible IANA resolution uses the earlier occurrence on overlap and
    // moves a nonexistent local time forward by the length of the gap.
    if starts > now {
        date = date.checked_sub(jiff::Span::new().days(days))?;
        starts = zone.to_timestamp(date.to_datetime(time))?;
    }
    let next = date.checked_add(jiff::Span::new().days(days))?;
    Ok(Slot {
        date: date.to_string(),
        starts: starts.as_millisecond(),
        next: zone.to_timestamp(next.to_datetime(time))?.as_millisecond(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn untouched_default_follows_named_host_but_explicit_utc_and_custom_zones_win() {
        let host = TimeZone::get("Asia/Omsk").unwrap();
        assert_eq!(
            effective_zone("UTC", 1, Some(&host)).iana_name(),
            Some("Asia/Omsk")
        );
        assert_eq!(effective_zone("UTC", 2, Some(&host)), TimeZone::UTC);
        assert_eq!(
            effective_zone("Europe/Paris", 1, Some(&host)).iana_name(),
            Some("Europe/Paris")
        );
        assert_eq!(effective_zone("UTC", 1, None), TimeZone::UTC);
    }

    #[test]
    fn coalesces_long_outage_to_latest_anchor_and_uses_earliest_local_start() {
        let at = |stamp: &str| stamp.parse::<Timestamp>().unwrap().as_millisecond();
        let when = |stamp| {
            calculate(
                at(stamp),
                &TimeZone::UTC,
                "05:10".parse().unwrap(),
                "2026-01-01".parse().unwrap(),
                3,
            )
            .unwrap()
        };
        let before = when("2026-02-06T05:09:59Z");
        assert_eq!(before.date, "2026-02-03");
        assert_eq!(before.next, at("2026-02-06T05:10:00Z"));
        assert_eq!(when("2026-02-06T05:10:00Z").date, "2026-02-06");
    }

    #[test]
    fn handles_spring_gap_and_does_not_repeat_a_fall_slot() {
        let zone = TimeZone::get("America/New_York").unwrap();
        let local = "02:30".parse().unwrap();
        let anchor = "1970-01-01".parse().unwrap();
        let at = |stamp: &str| stamp.parse::<Timestamp>().unwrap().as_millisecond();
        let spring = calculate(at("2026-03-08T07:29:59Z"), &zone, local, anchor, 1).unwrap();
        assert_eq!(spring.date, "2026-03-07");
        assert_eq!(spring.next, at("2026-03-08T07:30:00Z"));
        let fall =
            |stamp| calculate(at(stamp), &zone, "01:30".parse().unwrap(), anchor, 1).unwrap();
        assert_eq!(fall("2026-11-01T05:29:59Z").date, "2026-10-31");
        assert_eq!(fall("2026-11-01T05:30:00Z"), fall("2026-11-01T06:30:00Z"));
    }

    #[tokio::test]
    async fn inherits_custom_server_zone_without_changing_legacy_times() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::open_database(&dir.path().join("cal.sqlite"))
            .await
            .unwrap();
        let mut conn = db.acquire().await.unwrap();
        sqlx::query("UPDATE schedule_config SET timezone='Asia/Omsk',daily_local_time='08:17'")
            .execute(&mut *conn)
            .await
            .unwrap();
        let at = "2026-12-16T02:17:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_millisecond();
        // Emulate the inherited row of an installation with a custom hour
        // before applying the new migration.
        sqlx::query(
            "UPDATE recommendation_schedules SET local_time=NULL WHERE kind='weekly_releases'",
        )
        .execute(&mut *conn)
        .await
        .unwrap();
        sqlx::raw_sql(include_str!(
            "../../migrations/0110_weekly_release_schedule.sql"
        ))
        .execute(&mut *conn)
        .await
        .unwrap();
        let inherited = mechanism(&mut conn, "weekly_releases", at).await.unwrap();
        assert_eq!(inherited.slot.starts, at);
        sqlx::query("UPDATE recommendation_schedules SET enabled=0,timezone='UTC',local_time='05:17' WHERE kind='weekly_releases'")
            .execute(&mut *conn).await.unwrap();
        sqlx::query("UPDATE schedule_config SET daily_local_time='05:00'")
            .execute(&mut *conn)
            .await
            .unwrap();
        sqlx::raw_sql(include_str!(
            "../../migrations/0110_weekly_release_schedule.sql"
        ))
        .execute(&mut *conn)
        .await
        .unwrap();
        assert_eq!(
            sqlx::query_scalar::<_, String>(
                "SELECT local_time FROM recommendation_schedules WHERE kind='weekly_releases'"
            )
            .fetch_one(&mut *conn)
            .await
            .unwrap(),
            "05:17"
        );
        sqlx::query("UPDATE schedule_config SET daily_local_time='08:17'")
            .execute(&mut *conn)
            .await
            .unwrap();
        let changed = mechanism(&mut conn, "weekly_releases", at).await.unwrap();
        assert!(!changed.enabled);
        assert_eq!(changed.slot.date, "2026-12-15");
        assert_eq!(
            mechanism(&mut conn, "daily_mix", at).await.unwrap().slot,
            inherited.slot
        );
    }

    #[tokio::test]
    async fn weekly_default_rolls_five_minutes_after_daily_even_over_dst() {
        let dir = tempfile::tempdir().unwrap();
        let db = crate::open_database(&dir.path().join("slots.sqlite"))
            .await
            .unwrap();
        let mut db = db.acquire().await.unwrap();
        sqlx::query("UPDATE schedule_config SET timezone='America/New_York'")
            .execute(&mut *db)
            .await
            .unwrap();
        let at = |s: &str| s.parse::<Timestamp>().unwrap().as_millisecond();
        let before = at("2026-03-08T09:04:59Z");
        let after = at("2026-03-08T09:05:00Z");
        assert_eq!(
            mechanism(&mut db, "daily_mix", before)
                .await
                .unwrap()
                .slot
                .date,
            "2026-03-08"
        );
        let weekly = mechanism(&mut db, "weekly_releases", before)
            .await
            .unwrap()
            .slot;
        assert_eq!(weekly.date, "2026-03-07");
        assert_eq!(weekly.next - weekly.starts, 23 * 3_600_000);
        assert_eq!(
            mechanism(&mut db, "weekly_releases", after)
                .await
                .unwrap()
                .slot
                .date,
            "2026-03-08"
        );
    }
}

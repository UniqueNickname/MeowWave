use super::{config::THEMATIC_REFRESH_DAYS, pipeline};
use jiff::{civil::Time, tz::TimeZone, Timestamp};
use sqlx::SqliteConnection;

pub(crate) struct Slots {
    pub(crate) daily: String,
    pub(crate) weekly: String,
    pub(crate) thematic: String,
    pub(crate) daily_started_at: i64,
    pub(crate) daily_next_at: i64,
}

pub(crate) async fn current_slots(
    db: &mut SqliteConnection,
    now: i64,
) -> Result<Slots, sqlx::Error> {
    let settings: Option<(String, String)> =
        sqlx::query_as("SELECT timezone, daily_local_time FROM schedule_config WHERE id = 1")
            .fetch_optional(db)
            .await?;
    let (timezone, local_time) = settings.as_ref().map_or(("UTC", "05:00"), |(zone, time)| {
        (zone.as_str(), time.as_str())
    });
    // Older versions accepted IANA-shaped strings without checking the database.
    let zone = TimeZone::get(timezone).unwrap_or(TimeZone::UTC);
    let time = local_time.parse().unwrap_or(Time::constant(5, 0, 0, 0));
    slots(now, &zone, time).map_err(|error| sqlx::Error::Protocol(error.to_string()))
}

fn slots(now: i64, zone: &TimeZone, time: Time) -> Result<Slots, jiff::Error> {
    let now = Timestamp::from_millisecond(now)?;
    let today = zone.to_datetime(now).date();
    let publish_at = zone.to_timestamp(today.to_datetime(time))?;
    let publication_date = if now < publish_at {
        today.yesterday()?
    } else {
        today
    };
    Ok(Slots {
        daily: publication_date.to_string(),
        weekly: publication_date.to_string(),
        thematic: thematic_slot(&publication_date.to_string()),
        daily_started_at: zone
            .to_timestamp(publication_date.to_datetime(time))?
            .as_millisecond(),
        daily_next_at: zone
            .to_timestamp(publication_date.tomorrow()?.to_datetime(time))?
            .as_millisecond(),
    })
}

fn thematic_slot(date: &str) -> String {
    let Some(day) = pipeline::days_from_date(date) else {
        return date.to_owned();
    };
    let start = day - day.rem_euclid(THEMATIC_REFRESH_DAYS);
    pipeline::date_string(start * pipeline::DAY_MS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(at: &str, zone: &str, time: &str) -> String {
        slots(
            at.parse::<Timestamp>().unwrap().as_millisecond(),
            &TimeZone::get(zone).unwrap(),
            time.parse().unwrap(),
        )
        .unwrap()
        .daily
    }

    #[test]
    fn thematic_slots_span_three_calendar_days() {
        assert_eq!(thematic_slot("1970-01-01"), "1970-01-01");
        assert_eq!(thematic_slot("1970-01-03"), "1970-01-01");
        assert_eq!(thematic_slot("1970-01-04"), "1970-01-04");
    }

    #[test]
    fn switches_at_local_five_even_when_utc_is_still_yesterday() {
        assert_eq!(
            slot("2026-12-11T22:59:59Z", "Asia/Omsk", "05:00"),
            "2026-12-11"
        );
        assert_eq!(
            slot("2026-12-11T23:00:00Z", "Asia/Omsk", "05:00"),
            "2026-12-12"
        );
    }

    #[test]
    fn slot_does_not_move_backward_during_repeated_clock_hour() {
        assert_eq!(
            slot("2026-11-01T05:29:59Z", "America/New_York", "01:30"),
            "2026-10-31"
        );
        assert_eq!(
            slot("2026-11-01T05:30:00Z", "America/New_York", "01:30"),
            "2026-11-01"
        );
        assert_eq!(
            slot("2026-11-01T06:00:00Z", "America/New_York", "01:30"),
            "2026-11-01"
        );
    }

    #[test]
    fn weekly_release_window_advances_with_daily_slot() {
        let zone = TimeZone::get("Asia/Omsk").unwrap();
        let midnight = "2026-12-11T18:00:00Z"
            .parse::<Timestamp>()
            .unwrap()
            .as_millisecond();
        let time = Time::constant(5, 0, 0, 0);
        assert_eq!(
            slots(midnight - 1, &zone, time).unwrap().weekly,
            "2026-12-11"
        );
        let next = slots(midnight, &zone, time).unwrap();
        assert_eq!(next.weekly, "2026-12-11");
        assert_eq!(next.daily, "2026-12-11");
        assert_eq!(next.daily_next_at, midnight + 5 * 3_600_000);
        let at_five = slots(next.daily_next_at, &zone, time).unwrap();
        assert_eq!(at_five.weekly, "2026-12-12");
        assert_eq!(at_five.weekly, at_five.daily);
    }
}

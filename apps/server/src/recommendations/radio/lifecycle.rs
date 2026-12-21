//! Station freshness uses the seed kind's inherited/overridden IANA clock.
//! Embeat observations are pinned by snapshot::prepare and do not schedule work.
use jiff::{civil::Time, tz::TimeZone, Span, Timestamp};
use sqlx::SqliteConnection;

use super::snapshot::Snapshot;
use crate::recommendations::models::SeedKind;

pub(crate) const RETRY_MS: i64 = 60 * 60 * 1000;

#[derive(sqlx::FromRow)]
struct Rule {
    freshness_days: i32,
    activity_days: i32,
    timezone: Option<String>,
    local_time: Option<String>,
    enabled: bool,
}

pub(crate) struct Policy {
    zone: TimeZone,
    clock: Time,
    days: i32,
    activity_days: i32,
    pub(crate) enabled: bool,
}

fn bad_calendar(_: jiff::Error) -> sqlx::Error {
    sqlx::Error::Protocol("Invalid station clock".into())
}

impl Policy {
    pub(crate) async fn read(
        db: &mut SqliteConnection,
        kind: SeedKind,
    ) -> Result<Self, sqlx::Error> {
        let rule: Rule = sqlx::query_as(
            "SELECT p.freshness_days,p.activity_days,r.timezone,r.local_time,r.enabled
             FROM radio_snapshot_policy p JOIN recommendation_schedules r ON r.kind='radio_'||p.seed_kind
             WHERE p.seed_kind=?",
        )
        .bind(kind.as_str())
        .fetch_one(&mut *db)
        .await?;
        let (server_zone, server_time) = crate::scheduler::calendar::server_clock(db).await?;
        let zone = match rule.timezone {
            Some(zone) => TimeZone::get(&zone).map_err(bad_calendar)?,
            None => server_zone,
        };
        Ok(Self {
            zone,
            clock: rule
                .local_time
                .unwrap_or(server_time)
                .parse()
                .map_err(bad_calendar)?,
            days: rule.freshness_days,
            activity_days: rule.activity_days,
            enabled: rule.enabled,
        })
    }

    pub(crate) fn due_at(&self, published: i64) -> Result<i64, sqlx::Error> {
        let at = Timestamp::from_millisecond(published).map_err(bad_calendar)?;
        let day = self
            .zone
            .to_datetime(at)
            .date()
            .checked_add(Span::new().days(self.days))
            .map_err(bad_calendar)?;
        Ok(self
            .zone
            .to_timestamp(day.to_datetime(self.clock))
            .map_err(bad_calendar)?
            .as_millisecond())
    }

    /// Exclusive publication cutoff for due stations; active window uses
    /// local calendar midnight, not a drifting multiple of 24 hours.
    pub(crate) fn cutoffs(&self, now: i64) -> Result<(i64, i64), sqlx::Error> {
        let at = Timestamp::from_millisecond(now).map_err(bad_calendar)?;
        let today = self.zone.to_datetime(at).date();
        let before = at
            < self
                .zone
                .to_timestamp(today.to_datetime(self.clock))
                .map_err(bad_calendar)?;
        let midnight = |days| -> Result<i64, sqlx::Error> {
            let date = today
                .checked_sub(Span::new().days(days))
                .map_err(bad_calendar)?;
            Ok(self
                .zone
                .to_timestamp(date.to_datetime(Time::MIN))
                .map_err(bad_calendar)?
                .as_millisecond())
        };
        Ok((
            midnight(self.days - i32::from(!before))?,
            midnight(self.activity_days)?,
        ))
    }

    pub(crate) fn due(&self, snapshot: Option<&Snapshot>, now: i64) -> Result<bool, sqlx::Error> {
        match snapshot {
            Some(snapshot) => Ok(self.due_at(snapshot.generated_at)? <= now),
            None => Ok(true),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn freshness_follows_three_local_calendar_days_through_dst() {
        let policy = Policy {
            zone: TimeZone::get("America/New_York").unwrap(),
            clock: "05:30".parse().unwrap(),
            days: 3,
            activity_days: 30,
            enabled: true,
        };
        let time = |text: &str| text.parse::<Timestamp>().unwrap().as_millisecond();
        let published = time("2026-03-06T10:30:00Z");
        let due = time("2026-03-09T09:30:00Z");
        assert_eq!(policy.due_at(published).unwrap(), due);
        assert!(policy.cutoffs(due - 1).unwrap().0 <= published);
        assert!(policy.cutoffs(due).unwrap().0 > published);
        assert_eq!((due - published) / 3_600_000, 71);
    }
}

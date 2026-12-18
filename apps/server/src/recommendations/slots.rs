use sqlx::SqliteConnection;

use crate::scheduler::calendar::mechanism;

pub(crate) struct Slots {
    pub(crate) daily: String,
    pub(crate) weekly: String,
    pub(crate) thematic: String,
    pub(crate) acoustic: String,
    pub(crate) daily_started_at: i64,
    #[cfg(test)]
    pub(crate) daily_next_at: i64,
    pub(crate) weekly_next_at: i64,
}

pub(crate) async fn current_slots(
    db: &mut SqliteConnection,
    now: i64,
) -> Result<Slots, sqlx::Error> {
    let daily = mechanism(&mut *db, "daily_mix", now).await?.slot;
    let weekly = mechanism(&mut *db, "weekly_releases", now).await?.slot;
    let thematic = mechanism(&mut *db, "thematic", now).await?.slot;
    let acoustic = mechanism(db, "acoustic", now).await?.slot;
    Ok(Slots {
        daily: daily.date,
        daily_started_at: daily.starts,
        #[cfg(test)]
        daily_next_at: daily.next,
        weekly: weekly.date,
        weekly_next_at: weekly.next,
        thematic: thematic.date,
        acoustic: acoustic.date,
    })
}

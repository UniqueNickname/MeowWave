use serde::{Deserialize, Serialize};
use sqlx::{FromRow, SqliteConnection};

use crate::{
    auth::{iso_time, AuthFailure},
    recommendations::settings::Generation,
};

pub(super) const RULES: [(&str, u8, Option<&str>); 9] = [
    ("prepare", 1, Some("04:50")),
    ("daily_mix", 1, None),
    ("weekly_releases", 1, Some("05:05")),
    ("thematic", 3, Some("05:10")),
    ("acoustic", 3, Some("05:15")),
    ("discovery", 3, Some("05:20")),
    ("forgotten", 7, Some("05:25")),
    ("radio_recording", 3, Some("05:30")),
    ("radio_artist", 3, Some("05:30")),
];

#[derive(Debug, Serialize, Deserialize, FromRow, PartialEq)]
#[serde(deny_unknown_fields)]
pub(in crate::admin) struct Rule {
    pub(super) kind: String,
    pub(super) enabled: bool,
    pub(super) interval_days: u8,
    pub(super) timezone: Option<String>,
    pub(super) local_time: Option<String>,
}

impl Rule {
    fn valid(&self) -> bool {
        RULES.iter().any(|(kind, _, _)| *kind == self.kind)
            && (1..=90).contains(&self.interval_days)
            && self.timezone.as_deref().is_none_or(|zone| {
                (1..=64).contains(&zone.len()) && jiff::tz::TimeZone::get(zone).is_ok()
            })
            && self.local_time.as_deref().map_or(
                matches!(self.kind.as_str(), "daily_mix" | "weekly_releases"),
                |time| {
                    let t = time.as_bytes();
                    matches!(t, [a,b,b':',c,d]
                        if [a,b,c,d].into_iter().all(u8::is_ascii_digit)
                           && t[..2] <= b"23"[..] && t[3..] <= b"59"[..])
                },
            )
    }
}

#[derive(Debug, Serialize, Deserialize, FromRow, PartialEq)]
#[serde(deny_unknown_fields)]
pub(in crate::admin) struct Dispatch {
    pub(super) max_concurrent: u8,
    pub(super) pause_ms: u16,
}

#[derive(Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(in crate::admin) struct Freshness {
    pub(super) recording: u8,
    pub(super) artist: u8,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(in crate::admin) struct Config {
    pub(super) rules: Vec<Rule>,
    pub(super) dispatch: Dispatch,
    pub(super) freshness: Freshness,
    pub(super) generation: Option<Generation>,
}

impl Config {
    pub(super) fn defaults() -> Self {
        Self {
            rules: RULES
                .iter()
                .map(|(kind, interval, time)| Rule {
                    kind: (*kind).into(),
                    enabled: true,
                    interval_days: *interval,
                    timezone: None,
                    local_time: time.map(str::to_owned),
                })
                .collect(),
            dispatch: Dispatch {
                max_concurrent: 1,
                pause_ms: 0,
            },
            freshness: Freshness {
                recording: 3,
                artist: 3,
            },
            generation: None,
        }
    }

    pub(super) fn valid(&self) -> bool {
        self.rules.len() == RULES.len()
            && self.rules.iter().all(Rule::valid)
            && RULES
                .iter()
                .all(|(kind, _, _)| self.rules.iter().filter(|r| r.kind == *kind).count() == 1)
            && (1..=2).contains(&self.dispatch.max_concurrent)
            && self.dispatch.pause_ms <= 30_000
            && (1..=30).contains(&self.freshness.recording)
            && (1..=30).contains(&self.freshness.artist)
            && self.generation.is_none_or(Generation::valid)
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::admin) enum Change {
    Save { version: i64, config: Config },
    Reset { version: i64 },
}

impl Change {
    pub(super) fn into_config(self) -> Result<(i64, Config, bool), AuthFailure> {
        let (version, config, reset) = match self {
            Self::Save { version, config } => (version, config, false),
            Self::Reset { version } => (version, Config::defaults(), true),
        };
        if !(1..9_007_199_254_740_991).contains(&version) || !config.valid() {
            return Err(AuthFailure::Validation);
        }
        Ok((version, config, reset))
    }
}

pub(super) async fn freshness(db: &mut SqliteConnection, kind: &str) -> Result<u8, sqlx::Error> {
    sqlx::query_scalar("SELECT freshness_days FROM radio_snapshot_policy WHERE seed_kind=?")
        .bind(kind)
        .fetch_one(db)
        .await
}

pub(super) async fn overview(
    db: &mut SqliteConnection,
    now: i64,
) -> Result<serde_json::Value, AuthFailure> {
    let (version, generation) = crate::recommendations::settings::read(db).await?;
    let (server_timezone, server_time): (String, String) =
        sqlx::query_as("SELECT timezone,daily_local_time FROM schedule_config WHERE id=1")
            .fetch_one(&mut *db)
            .await?;
    let dispatch: Dispatch =
        sqlx::query_as("SELECT max_concurrent,pause_ms FROM recommendation_dispatch WHERE id=1")
            .fetch_one(&mut *db)
            .await?;
    let mut rules = Vec::with_capacity(RULES.len());
    let mut timing = serde_json::Map::new();
    for (kind, _, _) in RULES {
        let rule: Rule = sqlx::query_as("SELECT kind,enabled,interval_days,timezone,local_time FROM recommendation_schedules WHERE kind=?")
            .bind(kind).fetch_one(&mut *db).await?;
        let calendar = crate::scheduler::calendar::mechanism(&mut *db, kind, now).await?;
        let last: Option<i64> = sqlx::query_scalar(
            "SELECT max(finished_at) FROM jobs WHERE kind=? AND status='succeeded'",
        )
        .bind(if kind == "prepare" {
            "recommendation_prepare"
        } else {
            kind
        })
        .fetch_one(&mut *db)
        .await?;
        timing.insert(
            kind.into(),
            serde_json::json!({
                "next_due": rule.enabled.then(|| iso_time(calendar.slot.next)).transpose()?,
                "last_success": last.map(iso_time).transpose()?,
            }),
        );
        rules.push(rule);
    }
    let freshness = Freshness {
        recording: freshness(&mut *db, "recording").await?,
        artist: freshness(&mut *db, "artist").await?,
    };
    let mut effective = generation.unwrap_or_else(Generation::defaults);
    if generation.is_none() {
        effective.radio_size =
            sqlx::query_scalar("SELECT target_size FROM radio_snapshot_config WHERE id=1")
                .fetch_one(&mut *db)
                .await?;
    }
    Ok(serde_json::json!({
        "version": version, "server_timezone": server_timezone, "server_time": server_time,
        "config": Config { rules, dispatch, freshness, generation },
        "effective_generation": effective,
        "timing": timing,
    }))
}

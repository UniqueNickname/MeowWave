//! Persisted generation overrides. NULL retains the effective deployment defaults.
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Generation {
    pub(crate) daily_size: u8,
    pub(crate) daily_familiar_pct: u8,
    pub(crate) thematic_size: u8,
    pub(crate) thematic_count: u8,
    pub(crate) thematic_familiar_pct: u8,
    pub(crate) weekly_home_size: u8,
    pub(crate) acoustic_size: u8,
    pub(crate) acoustic_count: u8,
    pub(crate) acoustic_familiar_pct: u8,
    pub(crate) discovery_size: u8,
    pub(crate) forgotten_size: u8,
    pub(crate) radio_size: u8,
    pub(crate) radio_familiar_pct: u8,
}

impl Generation {
    pub(crate) fn valid(self) -> bool {
        (1..=50).contains(&self.daily_size)
            && self.daily_familiar_pct <= 100
            && (1..=40).contains(&self.thematic_size)
            && (1..=6).contains(&self.thematic_count)
            && self.thematic_familiar_pct <= 100
            && (1..=30).contains(&self.weekly_home_size)
            && (3..=40).contains(&self.acoustic_size)
            && (1..=5).contains(&self.acoustic_count)
            && self.acoustic_familiar_pct <= 100
            && (3..=40).contains(&self.discovery_size)
            && (3..=40).contains(&self.forgotten_size)
            && (1..=50).contains(&self.radio_size)
            && self.radio_familiar_pct <= 100
    }

    pub(crate) fn defaults() -> Self {
        let mix = super::config::MixOptions::configured();
        let theme = super::config::ThemeOptions::configured();
        Self {
            daily_size: mix.size as u8,
            daily_familiar_pct: mix.familiar_pct as u8,
            thematic_size: theme.size as u8,
            thematic_count: theme.count as u8,
            thematic_familiar_pct: super::config::THEMATIC_FAMILIAR_PCT as u8,
            weekly_home_size: super::pipeline::WEEKLY_TARGET as u8,
            acoustic_size: 40,
            acoustic_count: 5,
            acoustic_familiar_pct: env_u8("MEOWWAVE_ACOUSTIC_FAMILIAR_PCT", 0, 100, 30),
            discovery_size: env_u8("MEOWWAVE_SPECIALIZED_TARGET", 3, 40, 40),
            forgotten_size: env_u8("MEOWWAVE_SPECIALIZED_TARGET", 3, 40, 40),
            radio_size: 50,
            radio_familiar_pct: super::config::RADIO_FAMILIAR_PCT as u8,
        }
    }
}

pub(crate) async fn read(
    db: &mut SqliteConnection,
) -> Result<(i64, Option<Generation>), sqlx::Error> {
    let (version, raw): (i64, Option<String>) =
        sqlx::query_as("SELECT version,generation FROM recommendation_preferences WHERE id=1")
            .fetch_one(db)
            .await?;
    let value = raw
        .map(|raw| serde_json::from_str(&raw))
        .transpose()
        .map_err(|_| sqlx::Error::Protocol("Invalid recommendation preferences".into()))?;
    Ok((version, value))
}

fn env_u8(key: &str, min: u8, max: u8, default: u8) -> u8 {
    std::env::var(key)
        .ok()
        .and_then(|raw| raw.parse().ok())
        .filter(|value| (min..=max).contains(value))
        .unwrap_or(default)
}

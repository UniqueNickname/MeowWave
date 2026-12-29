pub(super) const WEEKLY_WINDOW_DAYS: i64 = 6;
pub(super) const SESSION_TTL_MS: i64 = 86_400_000;
pub(super) const WAVE_INITIAL: usize = 8;
// Стартовые доли знакомых записей в выдаче (ADR-15): микс дня 60/40, волна 50/50,
// радио 20/80, тематические подборки 10/90; новинки недели по своей природе 0/100.
// Доли входят в версионируемую конфигурацию конвейера (CONFIG_VERSION).
#[derive(Clone, Copy)]
pub(super) struct MixOptions {
    pub(super) size: usize,
    pub(super) familiar_pct: usize,
}

impl MixOptions {
    pub(super) fn configured() -> Self {
        Self::parse(
            std::env::var("MEOWWAVE_DAILY_MIX_SIZE").ok().as_deref(),
            std::env::var("MEOWWAVE_DAILY_MIX_FAMILIAR_PCT")
                .ok()
                .as_deref(),
        )
    }

    fn parse(size: Option<&str>, familiar_pct: Option<&str>) -> Self {
        let setting = |value: Option<&str>, lower, upper, default| {
            value
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|v| (lower..=upper).contains(v))
                .unwrap_or(default)
        };
        Self {
            size: setting(size, 1, 50, 50),
            familiar_pct: setting(familiar_pct, 0, 100, 60),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct ThemeOptions {
    pub(super) count: usize,
    pub(super) size: usize,
    pub(super) minimum: Option<usize>,
}

impl ThemeOptions {
    pub(super) fn configured() -> Self {
        Self::parse(
            std::env::var("MEOWWAVE_THEMATIC_MAX_THEMES")
                .ok()
                .as_deref(),
            std::env::var("MEOWWAVE_THEMATIC_MAX_TRACKS")
                .ok()
                .as_deref(),
            std::env::var("MEOWWAVE_THEMATIC_MIN_TRACKS")
                .ok()
                .as_deref(),
        )
    }

    fn parse(count: Option<&str>, size: Option<&str>, minimum: Option<&str>) -> Self {
        let setting = |raw: Option<&str>, upper, default| {
            raw.and_then(|value| value.parse::<usize>().ok())
                .filter(|&value| (1..=upper).contains(&value))
                .unwrap_or(default)
        };
        let size = setting(size, 40, 40);
        Self {
            count: setting(count, 6, 6),
            size,
            minimum: minimum
                .and_then(|value| value.parse::<usize>().ok())
                .filter(|value| (1..=40).contains(value))
                .map(|value| value.min(size)),
        }
    }
}

pub(super) const WAVE_FAMILIAR_PCT: usize = 50;
pub(super) const RADIO_FAMILIAR_PCT: usize = 20;
pub(super) const THEMATIC_FAMILIAR_PCT: usize = 10;
pub(super) const PER_ARTIST: usize = 2;
pub(super) const DAILY_PER_ARTIST: usize = 3;
pub(super) const DAILY_PER_RELEASE: usize = 2;
// Недобор дневного микса ослабляет лимит артиста до 4 (docs/RECOMMENDATIONS.md).
pub(super) const PER_ARTIST_RELAX: usize = 4;
pub(super) const PER_RELEASE: usize = 1;
pub(super) const PER_WORK: usize = 2;
// История выдач хранится с запасом поверх мягкого семидневного кулдауна волны.
pub(super) const ISSUANCE_RETENTION_DAYS: i64 = 31;
pub(super) const WAVE_COOLDOWN_DAYS: i64 = 7;
pub(super) const WAVE_COOLDOWN_RELAX_DAYS: i64 = 1;
pub(super) const RADIO_HEARD_MS: i64 = 72 * 3_600_000;
pub(super) const RADIO_HEARD_RELAX_MS: i64 = 24 * 3_600_000;
// Отбор семян домашней карусели (RADIO.md): до 5+5, recent 30 дней с half-life 14,
// long 90 дней; признак отсутствует при нулевом max.
pub(super) const RADIO_SEEDS_PER_KIND: usize = 5;
pub(super) const SEED_RECENT_DAYS: i64 = 30;
pub(super) const SEED_HALF_LIFE_DAYS: f64 = 14.0;
pub(super) const SEED_LONG_DAYS: i64 = 90;
// THEMATIC_PLAYLISTS.md: прошлый недельный результат — мягкий штраф: выдачи темы
// за последние семь суток получают половину базового score, но не исключаются.
pub(super) const THEMATIC_PENALTY_DAYS: i64 = 7;
pub(super) const THEMATIC_PENALTY_FACTOR: f64 = 0.5;
pub(super) const THEMATIC_OVERLAP_FACTOR: f64 = 0.35;
pub(super) const THEMATIC_MAX_OVERLAP: f64 = 0.8;
#[cfg(test)]
mod tests {
    use super::{MixOptions, ThemeOptions};

    #[test]
    fn theme_limits_are_bounded_and_small_targets_can_complete() {
        let limits = ThemeOptions::parse(Some("7"), Some("8"), Some("0"));
        assert_eq!((limits.count, limits.size, limits.minimum), (6, 8, None));
        let limits = ThemeOptions::parse(Some("3"), Some("40"), Some("18"));
        assert_eq!(
            (limits.count, limits.size, limits.minimum),
            (3, 40, Some(18))
        );
    }

    #[test]
    fn validates_size_and_familiar_ratio_without_changing_defaults() {
        let defaults = MixOptions::parse(Some("51"), Some("-2"));
        assert_eq!((defaults.size, defaults.familiar_pct), (50, 60));
        for ratio in ["0", "100"] {
            let configured = MixOptions::parse(Some("7"), Some(ratio));
            assert_eq!(
                (configured.size, configured.familiar_pct),
                (7, ratio.parse().unwrap())
            );
        }
    }
}

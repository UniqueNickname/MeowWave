// --- Семена домашней карусели радио (docs/RADIO.md, задача radio_seeds) ---

// Признаки семени собираются из суточных агрегатов слушания: recent-окно (30 дней)
// взвешивается экспонентой с half-life 14 дней, long-окно (90 дней) — грубая метка
// без затухания. Значения нормируются log1p(x)/log1p(max) по профилю пользователя.
#[derive(Clone, Default)]
pub(crate) struct RecordingSignals {
    pub(crate) time: f64,
    pub(crate) qualified: f64,
    pub(crate) repeats: f64,
    pub(crate) skips: f64,
    pub(crate) long_time: f64,
    pub(crate) liked: f64,
    pub(crate) engaged: bool,
    pub(crate) last_day: i64,
}

#[derive(Clone, Default)]
pub(crate) struct ArtistSignals {
    pub(crate) sum_time: f64,
    pub(crate) unique_tracks: f64,
    pub(crate) qualified: f64,
    pub(crate) liked_tracks: f64,
    pub(crate) long_time: f64,
    pub(crate) last_day: i64,
}

pub(crate) fn log_norm(value: f64, max: f64) -> f64 {
    if value <= 0.0 || max <= 0.0 {
        0.0
    } else {
        (1.0 + value).ln() / (1.0 + max).ln()
    }
}

// `0.35*time+.25*qualified+.15*repeats+.15*liked+.10*long-.25*quick_skip`.
pub(crate) fn recording_score(signal: &RecordingSignals, max: &RecordingSignals) -> f64 {
    0.35 * log_norm(signal.time, max.time)
        + 0.25 * log_norm(signal.qualified, max.qualified)
        + 0.15 * log_norm(signal.repeats, max.repeats)
        + 0.15 * log_norm(signal.liked, max.liked)
        + 0.10 * log_norm(signal.long_time, max.long_time)
        - 0.25 * log_norm(signal.skips, max.skips)
}

// `.35*sum_time+.22*unique_tracks+.18*qualified+.15*liked_tracks+.10*long`.
pub(crate) fn artist_score(signal: &ArtistSignals, max: &ArtistSignals) -> f64 {
    0.35 * log_norm(signal.sum_time, max.sum_time)
        + 0.22 * log_norm(signal.unique_tracks, max.unique_tracks)
        + 0.18 * log_norm(signal.qualified, max.qualified)
        + 0.15 * log_norm(signal.liked_tracks, max.liked_tracks)
        + 0.10 * log_norm(signal.long_time, max.long_time)
}

// Детерминированный порядок: скор по убыванию, при равенстве — более свежий
// контакт, затем id.
pub(crate) fn seed_cmp<T: Ord>(left: &(f64, i64, T), right: &(f64, i64, T)) -> std::cmp::Ordering {
    right
        .0
        .partial_cmp(&left.0)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then(right.1.cmp(&left.1))
        .then(left.2.cmp(&right.2))
}

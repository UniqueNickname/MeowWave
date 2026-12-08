// Персональные подборки, радио и потоки рекомендаций. Снимки подборок создаются
// лениво при первом обращении к списку в текущем слоте и публикуются однократно
// (детерминированный id снимка), потоки волны и радио живут сессией с TTL и
// пополняются батчами по expected_revision с идемпотентным повтором ответа.

use std::{
    collections::{BTreeMap, HashMap, HashSet},
    net::SocketAddr,
    sync::Arc,
};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection, QueryRejection},
        ConnectInfo, DefaultBodyLimit, Path, Query, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::auth::{
    idempotency_key, iso_time, local_peer, now_ms, open_sealed, require_active, seal,
    ActiveAccount, AuthFailure,
};

mod pipeline;

use pipeline::{Boost, Candidate, CONFIG_VERSION};

const SLOT_HOUR_MS: i64 = 5 * 3_600_000;
const WEEKLY_WINDOW_DAYS: i64 = 6;
const SESSION_TTL_MS: i64 = 86_400_000;
const WAVE_INITIAL: usize = 8;
const DAILY_FAMILIAR: usize = 30;
const DAILY_FRESH: usize = 20;
// Стартовые доли знакомых записей в выдаче (ADR-15): микс дня 60/40, волна 50/50,
// радио 30/70, тематические подборки 10/90; новинки недели по своей природе 0/100.
// Доли входят в версионируемую конфигурацию конвейера (CONFIG_VERSION).
const DAILY_FAMILIAR_PCT: usize = 60;
const WAVE_FAMILIAR_PCT: usize = 50;
const RADIO_FAMILIAR_PCT: usize = 30;
const THEMATIC_FAMILIAR_PCT: usize = 10;
const PER_ARTIST: usize = 2;
// Недобор дневного микса ослабляет лимит артиста до 4 (DAILY_MIX.md).
const PER_ARTIST_RELAX: usize = 4;
const PER_RELEASE: usize = 1;
const PER_WORK: usize = 2;
// История выдач хранится с запасом поверх мягкого семидневного кулдауна волны.
const ISSUANCE_RETENTION_DAYS: i64 = 31;
const WAVE_COOLDOWN_DAYS: i64 = 7;
const WAVE_COOLDOWN_RELAX_DAYS: i64 = 1;
const RADIO_HEARD_MS: i64 = 72 * 3_600_000;
const RADIO_HEARD_RELAX_MS: i64 = 24 * 3_600_000;
// RADIO.md: оба типа радио запускают 8 элементов.
const RADIO_START: usize = 8;
// Отбор семян домашней карусели (RADIO.md): до 5+5, recent 30 дней с half-life 14,
// long 90 дней; признак отсутствует при нулевом max.
const RADIO_SEEDS_PER_KIND: usize = 5;
const SEED_RECENT_DAYS: i64 = 30;
const SEED_HALF_LIFE_DAYS: f64 = 14.0;
const SEED_LONG_DAYS: i64 = 90;
// THEMATIC_PLAYLISTS.md: прошлый недельный результат — мягкий штраф: выдачи темы
// за последние семь суток получают половину базового score, но не исключаются.
const THEMATIC_PENALTY_DAYS: i64 = 7;
const THEMATIC_PENALTY_FACTOR: f64 = 0.5;

struct Recommendations {
    database: SqlitePool,
    cursor: XChaCha20Poly1305,
}

pub(crate) fn router(database: SqlitePool, cursor: XChaCha20Poly1305) -> Router {
    Router::new()
        .route("/v1/me/recommendations/collections", get(list_collections))
        .route(
            "/v1/me/recommendations/collections/{collection_id}/items",
            get(list_collection_items),
        )
        .route("/v1/me/recommendations/radios", get(list_radios))
        .route("/v1/me/recommendations/streams", post(start_stream))
        .route(
            "/v1/me/recommendations/streams/{stream_id}/next",
            post(next_batch),
        )
        .layer(DefaultBodyLimit::max(32 * 1024))
        .with_state(Arc::new(Recommendations { database, cursor }))
}

#[derive(Clone, Copy, Debug)]
pub(crate) enum CollectionKind {
    DailyMix,
    WeeklyReleases,
    Thematic,
}

impl CollectionKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::DailyMix => "daily_mix",
            Self::WeeklyReleases => "weekly_releases",
            Self::Thematic => "thematic",
        }
    }
}

impl std::str::FromStr for CollectionKind {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "daily_mix" => Ok(Self::DailyMix),
            "weekly_releases" => Ok(Self::WeeklyReleases),
            "thematic" => Ok(Self::Thematic),
            _ => Err(()),
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CollectionPage {
    cursor: Option<String>,
    limit: Option<u16>,
    kind: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PageQuery {
    cursor: Option<String>,
    limit: Option<u16>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum StreamKind {
    Wave,
    Radio,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum SeedKind {
    Recording,
    Artist,
}

impl SeedKind {
    fn as_str(self) -> &'static str {
        match self {
            Self::Recording => "recording",
            Self::Artist => "artist",
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StreamCreate {
    kind: StreamKind,
    seed_kind: Option<SeedKind>,
    seed_id: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct StreamNext {
    expected_revision: i64,
    count: u16,
}

// Слот публикации — календарные сутки после порога из `schedule_config`
// (начально 05:00 UTC); недельная подборка привязана к понедельнику того же
// окна. До подключения базы часовых поясов порог действует в UTC.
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

// Вес с устойчивым jitter по хешу владельца, слота и записи: при равных
// признаках порядок кандидатов стабилен между запусками и не зависит от
// порядка выборки из базы.
fn jittered(
    pool: &pipeline::Pool,
    candidate: &Candidate,
    user: &str,
    slot: &str,
    now: i64,
    boost: Boost,
) -> f64 {
    let base = pool.score(candidate, now, boost);
    let hash = pipeline::seed_hash(user, slot, &candidate.id);
    let jitter = f64::from(u16::from_be_bytes([hash[0], hash[1]])) / f64::from(u16::MAX) * 1e-3;
    base + jitter
}

fn score_map(
    pool: &pipeline::Pool,
    candidates: &[Candidate],
    user: &str,
    slot: &str,
    now: i64,
    boost: Boost,
) -> HashMap<String, f64> {
    candidates
        .iter()
        .map(|candidate| {
            (
                candidate.id.clone(),
                jittered(pool, candidate, user, slot, now, boost),
            )
        })
        .collect()
}

async fn has_run(
    transaction: &mut SqliteConnection,
    user: &str,
    kind: &str,
    slot: &str,
    template_id: Option<&str>,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs
         WHERE user_id = ? AND kind = ? AND slot = ? AND template_id IS ?)",
    )
    .bind(user)
    .bind(kind)
    .bind(slot)
    .bind(template_id)
    .fetch_one(&mut *transaction)
    .await?)
}

// Ленивая публикация снимков текущего слота: существующие снимки не перезаписываются.
pub(crate) async fn ensure_runs(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    kind: Option<CollectionKind>,
    now: i64,
) -> Result<(), AuthFailure> {
    let user = &account.user_id;
    let hour_ms = slot_hour_ms(transaction).await?;
    let daily = daily_slot(now, hour_ms);
    let weekly = weekly_slot(now, hour_ms);
    let need_daily = kind.is_none_or(|kind| matches!(kind, CollectionKind::DailyMix))
        && !has_run(transaction, user, "daily_mix", &daily, None).await?;
    let need_weekly = kind.is_none_or(|kind| matches!(kind, CollectionKind::WeeklyReleases))
        && !has_run(transaction, user, "weekly_releases", &weekly, None).await?;
    let mut missing_templates = Vec::new();
    if kind.is_none_or(|kind| matches!(kind, CollectionKind::Thematic)) {
        for template in pipeline::templates(&mut *transaction).await? {
            if !has_run(transaction, user, "thematic", &daily, Some(&template.id)).await? {
                missing_templates.push(template);
            }
        }
    }
    if !need_daily && !need_weekly && missing_templates.is_empty() {
        return Ok(());
    }
    let pool = pipeline::build_pool(transaction, user, None, now).await?;
    if need_daily {
        publish_daily(transaction, account, &pool, &daily, now).await?;
    }
    if need_weekly {
        publish_weekly(transaction, account, &pool, &weekly, now).await?;
    }
    let mut published = 0usize;
    for template in missing_templates {
        if published >= pipeline::TEMPLATE_LIMIT {
            break;
        }
        if publish_thematic(transaction, account, &pool, &daily, now, &template).await? {
            published += 1;
        }
    }
    Ok(())
}

async fn publish_daily(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let cooldown = pipeline::recent_run_ids(transaction, &account.user_id, "daily_mix", 3).await?;
    let scores = score_map(
        pool,
        &pool.candidates,
        &account.user_id,
        slot,
        now,
        Boost::default(),
    );
    let mut familiar = Vec::new();
    let mut fresh = Vec::new();
    for candidate in &pool.candidates {
        if candidate.familiar {
            familiar.push(candidate.clone());
        } else {
            fresh.push(candidate.clone());
        }
    }
    // Отказ от записей последних дневных миксов действует, только если
    // остальных кандидатов хватает на полную цель.
    if familiar.len() + fresh.len() >= pipeline::DAILY_TARGET {
        familiar.retain(|candidate| !cooldown.contains(&candidate.id));
        fresh.retain(|candidate| !cooldown.contains(&candidate.id));
    }
    let known = pipeline::diversify(
        familiar,
        &scores,
        DAILY_FAMILIAR,
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        None,
        pool,
    );
    let mut taken: HashSet<&str> = known.iter().map(|c| c.id.as_str()).collect();
    let mut discovery = pipeline::diversify(
        fresh
            .into_iter()
            .filter(|c| !taken.contains(c.id.as_str()))
            .collect(),
        &scores,
        DAILY_FRESH,
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        None,
        pool,
    );
    // Недобор одной половины квоты 30/20 добирается остатком всего пула.
    if known.len() + discovery.len() < pipeline::DAILY_TARGET {
        taken.extend(discovery.iter().map(|c| c.id.as_str()));
        let rest: Vec<Candidate> = pool
            .candidates
            .iter()
            .filter(|c| !taken.contains(c.id.as_str()))
            .cloned()
            .collect();
        let extra = pipeline::DAILY_TARGET - known.len() - discovery.len();
        // Недобор ослабляет мягкие ограничения: отказ прошлых миксов уже снят
        // выше, лимит артиста поднимается до 4 (DAILY_MIX.md).
        discovery.extend(pipeline::diversify(
            rest,
            &scores,
            extra,
            PER_ARTIST_RELAX,
            PER_RELEASE,
            PER_WORK,
            None,
            pool,
        ));
    }
    let mix = interleave(known, discovery, 100 - DAILY_FAMILIAR_PCT);
    let state = if mix.len() >= pipeline::DAILY_TARGET {
        "ready"
    } else if mix.len() >= pipeline::DAILY_MINIMUM {
        "partial"
    } else {
        "stale"
    };
    insert_run(
        transaction,
        account,
        pool,
        "daily_mix",
        slot,
        None,
        None,
        state,
        &mix,
        now,
    )
    .await
}

// Знакомые и новые записи чередуются по конфигурируемой доле новых (ADR-15):
// аккумулятор выдаёт новую позицию, когда накопленная доля пересекает процент
// (алгоритм Брезенхэма). При fresh_pct = 40 ритм совпадает с прежним 3:2.
// Пустой сегмент заполняется другим (MY_WAVE.md).
fn interleave(known: Vec<Candidate>, fresh: Vec<Candidate>, fresh_pct: usize) -> Vec<Candidate> {
    let mut out = Vec::with_capacity(known.len() + fresh.len());
    let (mut k, mut f) = (0usize, 0usize);
    let mut err: i64 = 0;
    while k < known.len() || f < fresh.len() {
        err += fresh_pct as i64;
        let want_fresh = if f >= fresh.len() {
            false
        } else if k >= known.len() {
            true
        } else {
            err >= 100
        };
        if want_fresh {
            out.push(fresh[f].clone());
            f += 1;
            err -= 100;
        } else {
            out.push(known[k].clone());
            k += 1;
        }
    }
    out
}

// Квота знакомых при округлении до ближайшего целого (ADR-15).
fn familiar_quota(wanted: usize, familiar_pct: usize) -> usize {
    (wanted * familiar_pct + 50) / 100
}

async fn publish_weekly(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let from = pipeline::date_string(now - WEEKLY_WINDOW_DAYS * pipeline::DAY_MS);
    let to = pipeline::date_string(now);
    let scores = score_map(
        pool,
        &pool.candidates,
        &account.user_id,
        slot,
        now,
        Boost::default(),
    );
    // Одна ведущая запись на релиз: максимальный вес среди его записей.
    let mut best: BTreeMap<String, Candidate> = BTreeMap::new();
    for candidate in &pool.candidates {
        let Some(date) = candidate.first_date.as_deref() else {
            continue;
        };
        if date < from.as_str() || date > to.as_str() {
            continue;
        }
        let Some(release) = candidate.release_id.clone() else {
            continue;
        };
        let keep = best.get(&release).is_some_and(|existing| {
            scores.get(&existing.id).copied().unwrap_or(0.0)
                >= scores.get(&candidate.id).copied().unwrap_or(0.0)
        });
        if !keep {
            best.insert(release, candidate.clone());
        }
    }
    let selected = pipeline::diversify(
        best.into_values().collect(),
        &scores,
        pipeline::WEEKLY_TARGET,
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        None,
        pool,
    );
    let state = if selected.len() >= pipeline::WEEKLY_TARGET {
        "ready"
    } else if selected.is_empty() {
        "stale"
    } else {
        "partial"
    };
    insert_run(
        transaction,
        account,
        pool,
        "weekly_releases",
        slot,
        None,
        None,
        state,
        &selected,
        now,
    )
    .await
}

async fn publish_thematic(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    slot: &str,
    now: i64,
    template: &pipeline::Template,
) -> Result<bool, AuthFailure> {
    let matching: Vec<Candidate> = pool
        .candidates
        .iter()
        .filter(|candidate| pipeline::matches(&template.predicate, candidate))
        .cloned()
        .collect();
    if matching.len() < template.min_candidates {
        return Ok(false);
    }
    // Мягкий штраф прошлой недели (THEMATIC_PLAYLISTS.md): записи, выданные темой
    // за последние семь суток, получают долю базового score. Штраф не исключает
    // кандидатов и не зависит от размера пула — публикацию по-прежнему ограничивает
    // только min_candidates.
    let penalized = pipeline::recent_issuances(
        transaction,
        &account.user_id,
        "thematic",
        THEMATIC_PENALTY_DAYS,
        now,
    )
    .await?;
    let mut scores = score_map(
        pool,
        &matching,
        &account.user_id,
        slot,
        now,
        Boost::default(),
    );
    if !penalized.is_empty() {
        for (id, score) in &mut scores {
            if penalized.contains(id) {
                *score *= THEMATIC_PENALTY_FACTOR;
            }
        }
    }
    // Стартовая доля знакомых 10/90 (ADR-15): квота знакомых округляется, остаток
    // добирается новыми; пустой сегмент заполняется другим.
    let (known, fresh): (Vec<Candidate>, Vec<Candidate>) = matching
        .into_iter()
        .partition(|candidate| candidate.familiar);
    let known_quota = familiar_quota(template.size, THEMATIC_FAMILIAR_PCT);
    let known_picked = pipeline::diversify(
        known,
        &scores,
        known_quota,
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        None,
        pool,
    );
    let used: HashSet<&str> = known_picked.iter().map(|c| c.id.as_str()).collect();
    let fresh_picked = pipeline::diversify(
        fresh
            .into_iter()
            .filter(|c| !used.contains(c.id.as_str()))
            .collect(),
        &scores,
        template.size - known_picked.len(),
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        None,
        pool,
    );
    let selected = interleave(known_picked, fresh_picked, 100 - THEMATIC_FAMILIAR_PCT);
    if selected.is_empty() {
        return Ok(false);
    }
    let state = if selected.len() >= template.size {
        "ready"
    } else {
        "partial"
    };
    let title_vars = json!({
        "title_key": template.title_key,
        "template_version": template.version,
        "decade": template.predicate.decade.map(|decade| decade.to_string()).unwrap_or_default(),
    });
    insert_run(
        transaction,
        account,
        pool,
        "thematic",
        slot,
        Some(&template.id),
        Some(title_vars),
        state,
        &selected,
        now,
    )
    .await?;
    Ok(true)
}

#[allow(clippy::too_many_arguments)]
async fn insert_run(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &pipeline::Pool,
    kind: &str,
    slot: &str,
    template_id: Option<&str>,
    title_vars: Option<Value>,
    state: &str,
    items: &[Candidate],
    now: i64,
) -> Result<(), AuthFailure> {
    // Детерминированный id снимка: повторная публикация того же слота — та же строка.
    let seed_key = format!(
        "meowwave/collection/{}/{}/{}/{}",
        account.user_id,
        kind,
        slot,
        template_id.unwrap_or("")
    );
    let id = Uuid::new_v5(&Uuid::NAMESPACE_URL, seed_key.as_bytes()).to_string();
    let inserted = sqlx::query(
        "INSERT INTO recommendation_runs
           (id, user_id, kind, slot, template_id, config_version, state, profile_version, title_vars, published_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (id) DO NOTHING",
    )
    .bind(&id)
    .bind(&account.user_id)
    .bind(kind)
    .bind(slot)
    .bind(template_id)
    .bind(CONFIG_VERSION)
    .bind(state)
    .bind(pool.profile_version)
    .bind(title_vars.map(|value| value.to_string()))
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    if inserted.rows_affected() == 0 {
        return Ok(());
    }
    for (position, item) in items.iter().enumerate() {
        sqlx::query(
            "INSERT INTO recommendation_run_items (run_id, position, recording_id) VALUES (?, ?, ?)",
        )
        .bind(&id)
        .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
        .bind(&item.id)
        .execute(&mut *transaction)
        .await?;
    }
    record_issuances(transaction, &account.user_id, kind, items, now).await
}

// Учёт истории выдач между днями: каждая выдача механизма (снимок, батч волны
// или радио) фиксируется на сутки; выдача не равна прослушиванию (MY_WAVE.md).
// Строки старше окна хранения удаляются той же транзакцией.
async fn record_issuances(
    transaction: &mut SqliteConnection,
    user: &str,
    mechanism: &str,
    items: &[Candidate],
    now: i64,
) -> Result<(), AuthFailure> {
    let day = pipeline::date_string(now);
    for item in items {
        sqlx::query(
            "INSERT INTO recommendation_issuances (user_id, mechanism, day, recording_id, issued_at)
             VALUES (?, ?, ?, ?, ?)
             ON CONFLICT (user_id, mechanism, day, recording_id) DO NOTHING",
        )
        .bind(user)
        .bind(mechanism)
        .bind(&day)
        .bind(&item.id)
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

fn decode_cursor<T: for<'de> Deserialize<'de>>(
    cipher: &XChaCha20Poly1305,
    cursor: Option<&str>,
    context: &str,
) -> Result<Option<T>, AuthFailure> {
    let Some(cursor) = cursor else {
        return Ok(None);
    };
    if cursor.len() > 4096 {
        return Err(AuthFailure::Validation);
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| AuthFailure::Validation)?;
    let value =
        open_sealed(cipher, &bytes, context.as_bytes()).map_err(|_| AuthFailure::Validation)?;
    serde_json::from_value(value)
        .map(Some)
        .map_err(|_| AuthFailure::Validation)
}

fn page(status: StatusCode, items: Vec<Value>, next: Option<String>, has_more: bool) -> Response {
    let mut body = json!({ "items": items, "has_more": has_more });
    if let Some(next) = next {
        body["next_cursor"] = json!(next);
    }
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

fn item_json(position: i64, recording_id: String, release_id: Option<String>) -> Value {
    let mut item = json!({
        "position": position,
        "recording_id": recording_id,
        "provider_source_ids": [],
    });
    if let Some(release_id) = release_id {
        item["release_id"] = json!(release_id);
    }
    item
}

fn batch_json(
    stream_id: &str,
    revision: i64,
    state: &str,
    expires_at: i64,
    items: &[Candidate],
) -> Result<Value, AuthFailure> {
    let mut entries = Vec::with_capacity(items.len());
    for (position, candidate) in items.iter().enumerate() {
        entries.push(item_json(
            i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?,
            candidate.id.clone(),
            candidate.release_id.clone(),
        ));
    }
    Ok(json!({
        "id": stream_id,
        "revision": revision,
        "state": state,
        "expires_at": iso_time(expires_at)?,
        "items": entries,
    }))
}

fn batch_state(selected: usize, wanted: usize) -> &'static str {
    match selected {
        0 => "exhausted",
        n if n >= wanted => "ready",
        _ => "partial",
    }
}

// Строка снимка подборки: id, вид, слот, состояние, опубликовано, шаблон, переменные заголовка.
type CollectionRow = (
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
);

async fn list_collections(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    query: Result<Query<CollectionPage>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let kind = match query.kind.as_deref() {
        None => None,
        Some(value) => Some(
            value
                .parse::<CollectionKind>()
                .map_err(|_| AuthFailure::Validation)?,
        ),
    };
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    ensure_runs(&mut transaction, &account, kind, now).await?;
    let context = format!("recommendation-collections/{}", account.user_id);
    let (before, before_id): (i64, String) =
        decode_cursor(&state.cursor, query.cursor.as_deref(), &context)?
            .unwrap_or((i64::MAX, String::new()));
    let kind = kind.map(CollectionKind::as_str);
    let mut rows: Vec<CollectionRow> = sqlx::query_as(
        "SELECT id, kind, slot, state, published_at, template_id, title_vars
             FROM recommendation_runs
             WHERE user_id = ? AND (kind = ? OR ? IS NULL) AND (published_at, id) < (?, ?)
             ORDER BY published_at DESC, id DESC LIMIT ?",
    )
    .bind(&account.user_id)
    .bind(kind)
    .bind(kind)
    .bind(before)
    .bind(&before_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        let payload = json!([last.4, last.0]);
        Some(URL_SAFE_NO_PAD.encode(seal(&state.cursor, &payload, context.as_bytes())?))
    } else {
        None
    };
    transaction.commit().await?;
    let items = rows
        .into_iter()
        .map(|(id, kind, slot, state, published_at, template_id, title_vars)| -> Result<Value, AuthFailure> {
            let mut item = json!({
                "id": id,
                "kind": kind,
                "slot": slot,
                "published_at": iso_time(published_at)?,
                "state": state,
                "config_version": CONFIG_VERSION,
            });
            if let Some(template_id) = template_id {
                item["template_id"] = json!(template_id);
            }
            if let Some(title_vars) = title_vars {
                item["title_vars"] =
                    serde_json::from_str(&title_vars).map_err(|_| AuthFailure::Unavailable)?;
            }
            Ok(item)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(page(StatusCode::OK, items, next, has_more))
}

async fn list_collection_items(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(collection_id) = path.map_err(|_| AuthFailure::Validation)?;
    let collection_id = collection_id.to_string();
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = state.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let owned: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs WHERE id = ? AND user_id = ?)",
    )
    .bind(&collection_id)
    .bind(&account.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    if !owned {
        return Err(AuthFailure::RecommendationNotFound);
    }
    let context = format!("recommendation-items/{}/{}", account.user_id, collection_id);
    let before =
        decode_cursor::<i64>(&state.cursor, query.cursor.as_deref(), &context)?.unwrap_or(-1);
    let mut rows: Vec<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT position, recording_id,
                (SELECT t.release_id FROM release_tracks t
                  WHERE t.recording_id = recommendation_run_items.recording_id
                  ORDER BY t.release_id LIMIT 1) AS release_id
         FROM recommendation_run_items
         WHERE run_id = ? AND position > ?
         ORDER BY position LIMIT ?",
    )
    .bind(&collection_id)
    .bind(before)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next = if has_more {
        let position = rows.last().ok_or(AuthFailure::Unavailable)?.0;
        let payload = json!(position);
        Some(URL_SAFE_NO_PAD.encode(seal(&state.cursor, &payload, context.as_bytes())?))
    } else {
        None
    };
    transaction.commit().await?;
    let items = rows
        .into_iter()
        .map(|(position, recording_id, release_id)| item_json(position, recording_id, release_id))
        .collect();
    Ok(page(StatusCode::OK, items, next, has_more))
}

async fn list_radios(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = state.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = format!("recommendation-radios/{}", account.user_id);
    let (before, before_id): (i64, String) =
        decode_cursor(&state.cursor, query.cursor.as_deref(), &context)?
            .unwrap_or((i64::MAX, String::new()));
    let mut rows: Vec<(String, String, String, i64, String)> = sqlx::query_as(
        "SELECT id, seed_kind, seed_id, updated_at, source FROM radio_stations
         WHERE user_id = ? AND (updated_at, id) < (?, ?)
         ORDER BY updated_at DESC, id DESC LIMIT ?",
    )
    .bind(&account.user_id)
    .bind(before)
    .bind(&before_id)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        let payload = json!([last.3, last.0]);
        Some(URL_SAFE_NO_PAD.encode(seal(&state.cursor, &payload, context.as_bytes())?))
    } else {
        None
    };
    transaction.commit().await?;
    let items = rows
        .into_iter()
        .map(
            |(id, seed_kind, seed_id, updated_at, source)| -> Result<Value, AuthFailure> {
                Ok(json!({
                    "id": id,
                    "seed_kind": seed_kind,
                    "seed_id": seed_id,
                    "source": source,
                    "updated_at": iso_time(updated_at)?,
                }))
            },
        )
        .collect::<Result<Vec<_>, _>>()?;
    Ok(page(StatusCode::OK, items, next, has_more))
}

// Повтор с тем же Idempotency-Key возвращает сохранённый батч; то же ключ с
// другим телом или чужим потоком — IDEMPOTENCY_MISMATCH.
async fn find_stream_receipt(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    request_id: &str,
    digest: &[u8],
    stream_id: Option<&str>,
) -> Result<Option<Value>, AuthFailure> {
    let receipt: Option<(Vec<u8>, String, i64)> = sqlx::query_as(
        "SELECT digest, stream_id, revision FROM recommendation_stream_receipts
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((saved, bound_stream, revision)) = receipt else {
        return Ok(None);
    };
    if saved != digest || stream_id.is_some_and(|stream| bound_stream != stream) {
        return Err(AuthFailure::Conflict);
    }
    let stored: Option<String> = sqlx::query_scalar(
        "SELECT response FROM recommendation_stream_batches WHERE stream_id = ? AND revision = ?",
    )
    .bind(&bound_stream)
    .bind(revision)
    .fetch_optional(&mut *transaction)
    .await?;
    stored
        .map(|text| serde_json::from_str(&text).map_err(|_| AuthFailure::Unavailable))
        .transpose()
}

#[allow(clippy::too_many_arguments)]
async fn persist_batch(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    request_id: &str,
    digest: &[u8],
    stream_id: &str,
    revision: i64,
    body: &Value,
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO recommendation_stream_batches (stream_id, revision, response, created_at)
         VALUES (?, ?, ?, ?)",
    )
    .bind(stream_id)
    .bind(revision)
    .bind(body.to_string())
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    sqlx::query(
        "INSERT INTO recommendation_stream_receipts (user_id, device_id, request_id, digest, stream_id, revision)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(request_id)
    .bind(digest)
    .bind(stream_id)
    .bind(revision)
    .execute(&mut *transaction)
    .await?;
    Ok(())
}

async fn start_stream(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    input: Result<Json<StreamCreate>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let seed = match (input.kind, input.seed_kind, input.seed_id) {
        (StreamKind::Radio, Some(kind), Some(id)) => Some((kind, id.to_string())),
        (StreamKind::Wave, None, None) => None,
        _ => return Err(AuthFailure::Validation),
    };
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    if let Some(body) = find_stream_receipt(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        None,
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(response(StatusCode::CREATED, body));
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let station_id = match &seed {
        Some((seed_kind, seed_id)) => {
            Some(open_station(&mut transaction, &account, *seed_kind, seed_id, now).await?)
        }
        None => None,
    };
    let kind = if station_id.is_some() {
        "radio"
    } else {
        "wave"
    };
    let pool = pipeline::build_pool(
        &mut transaction,
        &account.user_id,
        Some(&account.device_id),
        now,
    )
    .await?;
    let boost = match &seed {
        Some((seed_kind, seed_id)) => {
            pool.seed_boost(Some((seed_kind.as_str(), seed_id.as_str())), now)
        }
        None => Boost::default(),
    };
    let slot = station_id.as_deref().unwrap_or("wave");
    let wanted = if station_id.is_some() {
        RADIO_START
    } else {
        WAVE_INITIAL
    };
    let scores = score_map(&pool, &pool.candidates, &account.user_id, slot, now, boost);
    // Мягкое окно прошлых выдач: волна исключает выдачи за 7 суток, радио —
    // квалифицированно слушавшиеся за 72 часа; при нехватке окно сужается.
    let eligible = if station_id.is_some() {
        // Явно выбранное семя-запись не подпадает под окно прослушивания (RADIO.md).
        let mut heard =
            pipeline::recently_heard(&mut transaction, &account.user_id, RADIO_HEARD_MS, now)
                .await?;
        let mut relaxed = pipeline::recently_heard(
            &mut transaction,
            &account.user_id,
            RADIO_HEARD_RELAX_MS,
            now,
        )
        .await?;
        if let Some((SeedKind::Recording, seed_id)) = seed.as_ref() {
            heard.remove(seed_id.as_str());
            relaxed.remove(seed_id.as_str());
        }
        pipeline::soft_candidates(&pool.candidates, &heard, &relaxed, wanted)
    } else {
        let cooldown = pipeline::recent_issuances(
            &mut transaction,
            &account.user_id,
            "wave",
            WAVE_COOLDOWN_DAYS,
            now,
        )
        .await?;
        let relaxed = pipeline::recent_issuances(
            &mut transaction,
            &account.user_id,
            "wave",
            WAVE_COOLDOWN_RELAX_DAYS,
            now,
        )
        .await?;
        pipeline::soft_candidates(&pool.candidates, &cooldown, &relaxed, wanted)
    };
    let mut items: Vec<Candidate> = Vec::new();
    if let Some((SeedKind::Recording, seed_id)) = seed.as_ref() {
        // Семенная запись открывает карусель, если доступна на устройстве.
        if let Some(candidate) = eligible.iter().find(|c| c.id == *seed_id) {
            items.push(candidate.clone());
        }
    }
    let used: HashSet<String> = items.iter().map(|c| c.id.clone()).collect();
    let rest: Vec<Candidate> = eligible
        .iter()
        .filter(|c| !used.contains(&c.id))
        .cloned()
        .collect();
    let seed_ref = seed.as_ref().map(|(_, id)| id.as_str());
    // Стартовая доля знакомых по ADR-15: радио 30/70, волна 50/50. Семенная запись
    // открывает карусель и учитывается как знакомая; квота распределяется на остаток.
    let familiar_pct = if station_id.is_some() {
        RADIO_FAMILIAR_PCT
    } else {
        WAVE_FAMILIAR_PCT
    };
    let wanted_rest = wanted - items.len();
    let (known, fresh): (Vec<Candidate>, Vec<Candidate>) =
        rest.into_iter().partition(|candidate| candidate.familiar);
    let known_picked = pipeline::diversify(
        known,
        &scores,
        familiar_quota(wanted_rest, familiar_pct),
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        seed_ref,
        &pool,
    );
    let picked: HashSet<&str> = known_picked.iter().map(|c| c.id.as_str()).collect();
    let fresh_picked = pipeline::diversify(
        fresh
            .into_iter()
            .filter(|c| !picked.contains(c.id.as_str()))
            .collect(),
        &scores,
        wanted_rest - known_picked.len(),
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        seed_ref,
        &pool,
    );
    items.extend(interleave(known_picked, fresh_picked, 100 - familiar_pct));
    record_issuances(&mut transaction, &account.user_id, kind, &items, now).await?;
    let stream_id = Uuid::new_v4().to_string();
    let expires_at = now
        .checked_add(SESSION_TTL_MS)
        .ok_or(AuthFailure::Unavailable)?;
    let issued: Vec<&str> = items.iter().map(|item| item.id.as_str()).collect();
    sqlx::query(
        "INSERT INTO recommendation_streams
           (id, user_id, device_id, station_id, kind, config_version, revision, issued, last_activity_at, expires_at)
         VALUES (?, ?, ?, ?, ?, ?, 1, ?, ?, ?)",
    )
    .bind(&stream_id)
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&station_id)
    .bind(kind)
    .bind(CONFIG_VERSION)
    .bind(serde_json::to_string(&issued).map_err(|_| AuthFailure::Unavailable)?)
    .bind(now)
    .bind(expires_at)
    .execute(&mut *transaction)
    .await?;
    if let Some(station_id) = &station_id {
        // Карусель станции — снимок выбранных при запуске записей.
        sqlx::query("DELETE FROM radio_station_items WHERE station_id = ?")
            .bind(station_id)
            .execute(&mut *transaction)
            .await?;
        for (position, item) in items.iter().enumerate() {
            sqlx::query(
                "INSERT INTO radio_station_items (station_id, position, recording_id) VALUES (?, ?, ?)",
            )
            .bind(station_id)
            .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
            .bind(&item.id)
            .execute(&mut *transaction)
            .await?;
        }
        sqlx::query("UPDATE radio_stations SET carousel_updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(station_id)
            .execute(&mut *transaction)
            .await?;
    }
    let body = batch_json(
        &stream_id,
        1,
        batch_state(items.len(), wanted),
        expires_at,
        &items,
    )?;
    persist_batch(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        &stream_id,
        1,
        &body,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::CREATED, body))
}

async fn open_station(
    transaction: &mut SqliteConnection,
    account: &ActiveAccount,
    seed_kind: SeedKind,
    seed_id: &str,
    now: i64,
) -> Result<String, AuthFailure> {
    let exists: bool = match seed_kind {
        SeedKind::Recording => {
            sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM recordings WHERE id = ? AND merged_to IS NULL)",
            )
            .bind(seed_id)
            .fetch_one(&mut *transaction)
            .await?
        }
        SeedKind::Artist => {
            sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artists WHERE id = ?)")
                .bind(seed_id)
                .fetch_one(&mut *transaction)
                .await?
        }
    };
    if !exists {
        return Err(match seed_kind {
            SeedKind::Recording => AuthFailure::TrackNotFound,
            SeedKind::Artist => AuthFailure::ArtistNotFound,
        });
    }
    let station: Option<String> = sqlx::query_scalar(
        "SELECT id FROM radio_stations WHERE user_id = ? AND seed_kind = ? AND seed_id = ?",
    )
    .bind(&account.user_id)
    .bind(seed_kind.as_str())
    .bind(seed_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(id) = station {
        // Явный запуск повышает daily-станцию до пользовательской (RADIO.md:
        // история хранит источник запуска), и задача radio_seeds её не удаляет.
        sqlx::query("UPDATE radio_stations SET updated_at = ?, source = 'user' WHERE id = ?")
            .bind(now)
            .bind(&id)
            .execute(&mut *transaction)
            .await?;
        return Ok(id);
    }
    let id = Uuid::new_v4().to_string();
    sqlx::query(
        "INSERT INTO radio_stations (id, user_id, seed_kind, seed_id, config_version, created_at, updated_at)
         VALUES (?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&id)
    .bind(&account.user_id)
    .bind(seed_kind.as_str())
    .bind(seed_id)
    .bind(CONFIG_VERSION)
    .bind(now)
    .bind(now)
    .execute(&mut *transaction)
    .await?;
    Ok(id)
}

// --- Семена домашней карусели радио (docs/RADIO.md, задача radio_seeds) ---

// Признаки семени собираются из суточных агрегатов слушания: recent-окно (30 дней)
// взвешивается экспонентой с half-life 14 дней, long-окно (90 дней) — грубая метка
// без затухания. Значения нормируются log1p(x)/log1p(max) по профилю пользователя.
#[derive(Clone, Default)]
struct RecordingSignals {
    time: f64,
    qualified: f64,
    repeats: f64,
    skips: f64,
    long_time: f64,
    liked: f64,
    engaged: bool,
    last_day: i64,
}

#[derive(Clone, Default)]
struct ArtistSignals {
    sum_time: f64,
    unique_tracks: f64,
    qualified: f64,
    liked_tracks: f64,
    long_time: f64,
    last_day: i64,
}

fn log_norm(value: f64, max: f64) -> f64 {
    if value <= 0.0 || max <= 0.0 {
        0.0
    } else {
        (1.0 + value).ln() / (1.0 + max).ln()
    }
}

// `0.35*time+.25*qualified+.15*repeats+.15*liked+.10*long-.25*quick_skip`.
fn recording_score(signal: &RecordingSignals, max: &RecordingSignals) -> f64 {
    0.35 * log_norm(signal.time, max.time)
        + 0.25 * log_norm(signal.qualified, max.qualified)
        + 0.15 * log_norm(signal.repeats, max.repeats)
        + 0.15 * log_norm(signal.liked, max.liked)
        + 0.10 * log_norm(signal.long_time, max.long_time)
        - 0.25 * log_norm(signal.skips, max.skips)
}

// `.35*sum_time+.22*unique_tracks+.18*qualified+.15*liked_tracks+.10*long`.
fn artist_score(signal: &ArtistSignals, max: &ArtistSignals) -> f64 {
    0.35 * log_norm(signal.sum_time, max.sum_time)
        + 0.22 * log_norm(signal.unique_tracks, max.unique_tracks)
        + 0.18 * log_norm(signal.qualified, max.qualified)
        + 0.15 * log_norm(signal.liked_tracks, max.liked_tracks)
        + 0.10 * log_norm(signal.long_time, max.long_time)
}

// Детерминированный порядок: скор по убыванию, при равенстве — более свежий
// контакт, затем id.
fn seed_cmp<T: Ord>(left: &(f64, i64, T), right: &(f64, i64, T)) -> std::cmp::Ordering {
    right
        .0
        .partial_cmp(&left.0)
        .unwrap_or(std::cmp::Ordering::Equal)
        .then(right.1.cmp(&left.1))
        .then(left.2.cmp(&right.2))
}

// Ежедневная задача radio_seeds: материализует домашнюю карусель «до 5+5» и
// обновляет карусели daily-станций не чаще раза в 72 часа. Пользовательские
// станции (явный запуск) задача не создаёт и не удаляет; при нулевых скорых
// серверных семян карусель пуста — доступен ручной старт (RADIO.md).
pub(crate) async fn refresh_radio_seeds(
    transaction: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let today = now.div_euclid(pipeline::DAY_MS);
    let floor = pipeline::date_string(now - SEED_LONG_DAYS * pipeline::DAY_MS);
    // Суточные агрегаты по записям за long-окно.
    let rows: Vec<(String, String, i64, i64, i64, i64)> = sqlx::query_as(
        "SELECT day, bucket, listened_ms, qualified, skips, repeats FROM listening_daily
         WHERE user_id = ?1 AND dimension = 'recording' AND day >= ?2",
    )
    .bind(user)
    .bind(&floor)
    .fetch_all(&mut *transaction)
    .await?;
    let liked: HashSet<String> =
        sqlx::query_scalar("SELECT entity_id FROM likes WHERE user_id = ? AND active = 1")
            .bind(user)
            .fetch_all(&mut *transaction)
            .await?
            .into_iter()
            .collect();
    // Первый исполнитель — первыйcredited по позиции, как в конвейере.
    let credits: Vec<(String, String)> = sqlx::query_as(
        "SELECT recording_id, artist_id FROM recording_credits
         WHERE role = 'credited' ORDER BY recording_id, position",
    )
    .fetch_all(&mut *transaction)
    .await?;
    let mut leads: HashMap<String, String> = HashMap::new();
    let mut credits_by_recording: HashMap<String, Vec<String>> = HashMap::new();
    for (recording_id, artist_id) in credits {
        leads
            .entry(recording_id.clone())
            .or_insert_with(|| artist_id.clone());
        credits_by_recording
            .entry(recording_id)
            .or_default()
            .push(artist_id);
    }
    let mut signals: HashMap<String, RecordingSignals> = HashMap::new();
    for (day, recording_id, listened_ms, qualified, skips, repeats) in rows {
        let Some(day_epoch) = pipeline::days_from_date(&day) else {
            continue;
        };
        let age = today - day_epoch;
        if !(0..=SEED_LONG_DAYS).contains(&age) {
            continue;
        }
        let decay = if age <= SEED_RECENT_DAYS {
            0.5_f64.powf(f64::from(i32::try_from(age).unwrap_or(i32::MAX)) / SEED_HALF_LIFE_DAYS)
        } else {
            0.0
        };
        let signal = signals.entry(recording_id).or_default();
        signal.time += listened_ms as f64 * decay;
        signal.qualified += qualified as f64 * decay;
        signal.repeats += repeats as f64 * decay;
        signal.skips += skips as f64 * decay;
        signal.long_time += listened_ms as f64;
        if decay > 0.0 && (listened_ms > 0 || qualified > 0) {
            signal.engaged = true;
        }
        signal.last_day = signal.last_day.max(day_epoch);
    }
    for (recording_id, signal) in &mut signals {
        if liked.contains(recording_id) {
            signal.liked = 1.0;
        }
    }
    let mut max_signal = RecordingSignals::default();
    for signal in signals.values() {
        max_signal.time = max_signal.time.max(signal.time);
        max_signal.qualified = max_signal.qualified.max(signal.qualified);
        max_signal.repeats = max_signal.repeats.max(signal.repeats);
        max_signal.skips = max_signal.skips.max(signal.skips);
        max_signal.long_time = max_signal.long_time.max(signal.long_time);
        max_signal.liked = max_signal.liked.max(signal.liked);
    }
    let mut recording_seeds: Vec<(f64, i64, String)> = signals
        .iter()
        .map(|(id, signal)| {
            (
                recording_score(signal, &max_signal),
                signal.last_day,
                id.clone(),
            )
        })
        .filter(|(score, _, _)| *score > 0.0)
        .collect();
    recording_seeds.sort_by(seed_cmp);
    // Статистика исполнителей считается по тем же записям и всем credited-артистам.
    let mut artist_signals: HashMap<String, ArtistSignals> = HashMap::new();
    for (recording_id, signal) in &signals {
        let Some(artists) = credits_by_recording.get(recording_id) else {
            continue;
        };
        for artist_id in artists {
            let entry = artist_signals.entry(artist_id.clone()).or_default();
            entry.sum_time += signal.time;
            entry.qualified += signal.qualified;
            entry.liked_tracks += signal.liked;
            entry.long_time += signal.long_time;
            if signal.engaged {
                entry.unique_tracks += 1.0;
            }
            entry.last_day = entry.last_day.max(signal.last_day);
        }
    }
    let mut max_artist = ArtistSignals::default();
    for signal in artist_signals.values() {
        max_artist.sum_time = max_artist.sum_time.max(signal.sum_time);
        max_artist.unique_tracks = max_artist.unique_tracks.max(signal.unique_tracks);
        max_artist.qualified = max_artist.qualified.max(signal.qualified);
        max_artist.liked_tracks = max_artist.liked_tracks.max(signal.liked_tracks);
        max_artist.long_time = max_artist.long_time.max(signal.long_time);
    }
    let mut artist_seeds: Vec<(f64, i64, String)> = artist_signals
        .iter()
        .map(|(id, signal)| {
            (
                artist_score(signal, &max_artist),
                signal.last_day,
                id.clone(),
            )
        })
        .filter(|(score, _, _)| *score > 0.0)
        .collect();
    artist_seeds.sort_by(seed_cmp);
    // Не более одного семени-записи на ведущего исполнителя (RADIO.md).
    let mut chosen_recordings: Vec<String> = Vec::new();
    let mut used_leads: HashSet<String> = HashSet::new();
    for seed in recording_seeds {
        if chosen_recordings.len() >= RADIO_SEEDS_PER_KIND {
            break;
        }
        if let Some(lead) = leads.get(&seed.2) {
            if !used_leads.insert(lead.clone()) {
                continue;
            }
        }
        chosen_recordings.push(seed.2);
    }
    let chosen_artists: Vec<String> = artist_seeds
        .into_iter()
        .take(RADIO_SEEDS_PER_KIND)
        .map(|(_, _, id)| id)
        .collect();

    // Семенные станции: идемпотентная вставка; устаревшие daily-строки удаляются,
    // пользовательские станции (source='user') остаются нетронутыми.
    let existing: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, seed_kind, seed_id FROM radio_stations WHERE user_id = ? AND source = 'daily'",
    )
    .bind(user)
    .fetch_all(&mut *transaction)
    .await?;
    let wanted: HashSet<(String, String)> = chosen_recordings
        .iter()
        .map(|id| ("recording".to_string(), id.clone()))
        .chain(
            chosen_artists
                .iter()
                .map(|id| ("artist".to_string(), id.clone())),
        )
        .collect();
    for (id, seed_kind, seed_id) in &existing {
        if !wanted.contains(&(seed_kind.clone(), seed_id.clone())) {
            sqlx::query("DELETE FROM radio_stations WHERE id = ?")
                .bind(id)
                .execute(&mut *transaction)
                .await?;
        }
    }
    for (seed_kind, seed_id) in wanted {
        sqlx::query(
            "INSERT INTO radio_stations
               (id, user_id, seed_kind, seed_id, config_version, created_at, updated_at, source)
             VALUES (?, ?, ?, ?, ?, ?, ?, 'daily')
             ON CONFLICT (user_id, seed_kind, seed_id) DO NOTHING",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(user)
        .bind(&seed_kind)
        .bind(&seed_id)
        .bind(CONFIG_VERSION)
        .bind(now)
        .bind(now)
        .execute(&mut *transaction)
        .await?;
    }
    rebuild_daily_carousels(transaction, user, now).await
}

async fn rebuild_daily_carousels(
    transaction: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let stale: Vec<(String, String, String)> = sqlx::query_as(
        "SELECT id, seed_kind, seed_id FROM radio_stations
         WHERE user_id = ? AND source = 'daily'
           AND (carousel_updated_at IS NULL OR carousel_updated_at <= ?)
         ORDER BY seed_kind, seed_id",
    )
    .bind(user)
    .bind(now - RADIO_HEARD_MS)
    .fetch_all(&mut *transaction)
    .await?;
    if stale.is_empty() {
        return Ok(());
    }
    let pool = pipeline::build_pool(transaction, user, None, now).await?;
    let mut heard = pipeline::recently_heard(transaction, user, RADIO_HEARD_MS, now).await?;
    let mut relaxed =
        pipeline::recently_heard(transaction, user, RADIO_HEARD_RELAX_MS, now).await?;
    for (station_id, seed_kind, seed_id) in stale {
        let boost = pool.seed_boost(Some((seed_kind.as_str(), seed_id.as_str())), now);
        let scores = score_map(&pool, &pool.candidates, user, &station_id, now, boost);
        // Семя станции не подпадает под окно прослушивания, как при явном запуске.
        if seed_kind == "recording" {
            heard.remove(seed_id.as_str());
            relaxed.remove(seed_id.as_str());
        }
        let eligible = pipeline::soft_candidates(&pool.candidates, &heard, &relaxed, RADIO_START);
        let mut items: Vec<Candidate> = Vec::new();
        if seed_kind == "recording" {
            if let Some(candidate) = eligible.iter().find(|c| c.id == seed_id) {
                items.push(candidate.clone());
            }
        }
        let used: HashSet<String> = items.iter().map(|c| c.id.clone()).collect();
        let rest: Vec<Candidate> = eligible
            .iter()
            .filter(|c| !used.contains(&c.id))
            .cloned()
            .collect();
        let seed_ref = (seed_kind == "recording").then_some(seed_id.as_str());
        items.extend(pipeline::diversify(
            rest,
            &scores,
            RADIO_START - items.len(),
            PER_ARTIST,
            PER_RELEASE,
            PER_WORK,
            seed_ref,
            &pool,
        ));
        sqlx::query("DELETE FROM radio_station_items WHERE station_id = ?")
            .bind(&station_id)
            .execute(&mut *transaction)
            .await?;
        for (position, item) in items.iter().enumerate() {
            sqlx::query(
                "INSERT INTO radio_station_items (station_id, position, recording_id) VALUES (?, ?, ?)",
            )
            .bind(&station_id)
            .bind(i64::try_from(position).map_err(|_| AuthFailure::Unavailable)?)
            .bind(&item.id)
            .execute(&mut *transaction)
            .await?;
        }
        sqlx::query("UPDATE radio_stations SET carousel_updated_at = ? WHERE id = ?")
            .bind(now)
            .bind(&station_id)
            .execute(&mut *transaction)
            .await?;
        record_issuances(transaction, user, "radio", &items, now).await?;
    }
    Ok(())
}

async fn next_batch(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<StreamNext>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(stream_id) = path.map_err(|_| AuthFailure::Validation)?;
    let stream_id = stream_id.to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !(1..=10).contains(&input.count) {
        return Err(AuthFailure::Validation);
    }
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let mut transaction = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    if let Some(body) = find_stream_receipt(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        Some(&stream_id),
    )
    .await?
    {
        transaction.commit().await?;
        return Ok(response(StatusCode::OK, body));
    }
    let stream: Option<(Option<String>, String, i64, String, i64)> = sqlx::query_as(
        "SELECT station_id, kind, revision, issued, expires_at FROM recommendation_streams
         WHERE id = ? AND user_id = ? AND device_id = ?",
    )
    .bind(&stream_id)
    .bind(&account.user_id)
    .bind(&account.device_id)
    .fetch_optional(&mut *transaction)
    .await?;
    let Some((station_id, kind, revision, issued, expires_at)) = stream else {
        return Err(AuthFailure::RecommendationStreamNotFound);
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    if expires_at < now {
        sqlx::query("DELETE FROM recommendation_streams WHERE id = ?")
            .bind(&stream_id)
            .execute(&mut *transaction)
            .await?;
        return Err(AuthFailure::RecommendationStreamNotFound);
    }
    if input.expected_revision != revision {
        return Err(AuthFailure::SyncConflict);
    }
    let mut issued: HashSet<String> =
        serde_json::from_str(&issued).map_err(|_| AuthFailure::Unavailable)?;
    let wanted = usize::from(input.count);
    let pool = pipeline::build_pool(
        &mut transaction,
        &account.user_id,
        Some(&account.device_id),
        now,
    )
    .await?;
    let (boost, seed_id) = match (kind.as_str(), station_id.as_deref()) {
        ("radio", Some(station_id)) => {
            let (seed_kind, seed_id): (String, String) =
                sqlx::query_as("SELECT seed_kind, seed_id FROM radio_stations WHERE id = ?")
                    .bind(station_id)
                    .fetch_one(&mut *transaction)
                    .await?;
            (
                pool.seed_boost(Some((seed_kind.as_str(), seed_id.as_str())), now),
                Some(seed_id),
            )
        }
        _ => (Boost::default(), None),
    };
    let slot = seed_id.as_deref().unwrap_or("wave");
    let scores = score_map(&pool, &pool.candidates, &account.user_id, slot, now, boost);
    let unseen: Vec<Candidate> = pool
        .candidates
        .iter()
        .filter(|c| !issued.contains(&c.id))
        .cloned()
        .collect();
    // Мягкое окно прошлых выдач между сессиями; канон сессии остаётся жёстким.
    let unseen = if station_id.is_some() {
        let heard =
            pipeline::recently_heard(&mut transaction, &account.user_id, RADIO_HEARD_MS, now)
                .await?;
        let relaxed = pipeline::recently_heard(
            &mut transaction,
            &account.user_id,
            RADIO_HEARD_RELAX_MS,
            now,
        )
        .await?;
        pipeline::soft_candidates(&unseen, &heard, &relaxed, wanted)
    } else {
        let cooldown = pipeline::recent_issuances(
            &mut transaction,
            &account.user_id,
            "wave",
            WAVE_COOLDOWN_DAYS,
            now,
        )
        .await?;
        let relaxed = pipeline::recent_issuances(
            &mut transaction,
            &account.user_id,
            "wave",
            WAVE_COOLDOWN_RELAX_DAYS,
            now,
        )
        .await?;
        pipeline::soft_candidates(&unseen, &cooldown, &relaxed, wanted)
    };
    // Стартовая доля знакомых по ADR-15: радио 30/70, волна 50/50; пустой сегмент
    // заполняется другим.
    let familiar_pct = if station_id.is_some() {
        RADIO_FAMILIAR_PCT
    } else {
        WAVE_FAMILIAR_PCT
    };
    let (known, fresh): (Vec<Candidate>, Vec<Candidate>) =
        unseen.into_iter().partition(|candidate| candidate.familiar);
    let known_picked = pipeline::diversify(
        known,
        &scores,
        familiar_quota(wanted, familiar_pct),
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        seed_id.as_deref(),
        &pool,
    );
    let picked: HashSet<&str> = known_picked.iter().map(|c| c.id.as_str()).collect();
    let fresh_picked = pipeline::diversify(
        fresh
            .into_iter()
            .filter(|c| !picked.contains(c.id.as_str()))
            .collect(),
        &scores,
        wanted - known_picked.len(),
        PER_ARTIST,
        PER_RELEASE,
        PER_WORK,
        seed_id.as_deref(),
        &pool,
    );
    let items = interleave(known_picked, fresh_picked, 100 - familiar_pct);
    record_issuances(&mut transaction, &account.user_id, &kind, &items, now).await?;
    let revision = revision.checked_add(1).ok_or(AuthFailure::Unavailable)?;
    let expires_at = now
        .checked_add(SESSION_TTL_MS)
        .ok_or(AuthFailure::Unavailable)?;
    issued.extend(items.iter().map(|item| item.id.clone()));
    let issued_json = {
        let mut ordered: Vec<&String> = issued.iter().collect();
        ordered.sort();
        serde_json::to_string(&ordered).map_err(|_| AuthFailure::Unavailable)?
    };
    let body = batch_json(
        &stream_id,
        revision,
        batch_state(items.len(), wanted),
        expires_at,
        &items,
    )?;
    sqlx::query(
        "UPDATE recommendation_streams
         SET revision = ?, issued = ?, last_activity_at = ?, expires_at = ? WHERE id = ?",
    )
    .bind(revision)
    .bind(&issued_json)
    .bind(now)
    .bind(expires_at)
    .bind(&stream_id)
    .execute(&mut *transaction)
    .await?;
    persist_batch(
        &mut transaction,
        &account,
        &request_id,
        digest.as_slice(),
        &stream_id,
        revision,
        &body,
        now,
    )
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, body))
}

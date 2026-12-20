// Ежедневная задача radio_seeds: материализует домашнюю карусель «до 5+5» и
// обновляет карусели daily-станций один раз в локальном слоте. Пользовательские
// станции (явный запуск) задача не создаёт и не удаляет; при нулевых скорых
// серверных семян карусель пуста — доступен ручной старт (RADIO.md).

use crate::auth::AuthFailure;
use crate::recommendations::config::{
    RADIO_SEEDS_PER_KIND, SEED_HALF_LIFE_DAYS, SEED_LONG_DAYS, SEED_RECENT_DAYS,
};
use crate::recommendations::pipeline;
use crate::recommendations::radio::carousel::{prepare_daily_carousels, publish_daily_carousels};
use crate::recommendations::radio::signals::{
    artist_score, recording_score, seed_cmp, ArtistSignals, RecordingSignals,
};
use crate::recommendations::CONFIG_VERSION;
use sqlx::SqliteConnection;
use std::collections::HashMap;
use std::collections::HashSet;
use uuid::Uuid;

#[cfg(test)]
pub(crate) async fn refresh_radio_seeds(
    transaction: &mut SqliteConnection,
    user: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let slot = crate::recommendations::current_slots(transaction, now)
        .await?
        .daily;
    refresh_scheduled_radio_seeds(transaction, user, &slot, 1, now, None).await
}

pub(crate) async fn refresh_scheduled_radio_seeds(
    transaction: &mut SqliteConnection,
    user: &str,
    slot: &str,
    revision: i64,
    now: i64,
    mode: Option<&str>,
) -> Result<(), AuthFailure> {
    use crate::recommendations::collections::storage::{publication_inputs, publish, PreparedRun};
    let archive_slot = mode.map_or_else(|| slot.to_owned(), |kind| format!("{slot}/{kind}"));
    let already: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs WHERE user_id=? AND kind='radio_seeds'
             AND slot=? AND generation_revision=?)",
    )
    .bind(user)
    .bind(&archive_slot)
    .bind(revision)
    .fetch_one(&mut *transaction)
    .await?;
    if already {
        return Ok(());
    }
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
        "WITH activity AS (
            SELECT bucket AS recording_id FROM listening_daily
                WHERE user_id = ?1 AND dimension = 'recording' AND day >= ?2
            UNION SELECT entity_id FROM likes WHERE user_id = ?1 AND active = 1
         )
         SELECT c.recording_id, c.artist_id FROM activity a
         JOIN recommendation_credits c ON c.recording_id = a.recording_id
         WHERE c.role = 'credited' ORDER BY c.recording_id, c.position",
    )
    .bind(user)
    .bind(&floor)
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
    for recording_id in liked {
        signals.entry(recording_id).or_default().liked = 1.0;
    }
    let hidden: Vec<String> =
        sqlx::query_scalar("SELECT recording_id FROM taste_recording_feedback WHERE user_id = ?")
            .bind(user)
            .fetch_all(&mut *transaction)
            .await?;
    for recording_id in hidden {
        signals.remove(&recording_id);
    }
    let disliked: HashSet<String> =
        sqlx::query_scalar("SELECT artist_id FROM disliked_artists WHERE user_id = ?")
            .bind(user)
            .fetch_all(&mut *transaction)
            .await?
            .into_iter()
            .collect();
    signals.retain(|id, _| {
        !credits_by_recording
            .get(id)
            .is_some_and(|artists| artists.iter().any(|artist| disliked.contains(artist)))
    });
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
    // Following an artist is also an explicit taste signal before listening
    // history has accumulated.
    let followed: Vec<String> = sqlx::query_scalar(
        "SELECT entity_id FROM canonical_followed_artists WHERE user_id = ? AND active = 1",
    )
    .bind(user)
    .fetch_all(&mut *transaction)
    .await?;
    for artist in followed {
        let signal = artist_signals.entry(artist).or_default();
        signal.liked_tracks = signal.liked_tracks.max(1.0);
    }
    artist_signals.retain(|artist, _| !disliked.contains(artist));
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
        "SELECT id, seed_kind, seed_id FROM radio_stations WHERE user_id = ? AND source = 'daily' AND (?2 IS NULL OR seed_kind=?2)",
    )
    .bind(user)
    .bind(mode)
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
        .filter(|(kind, _)| mode.is_none_or(|mode| kind == mode))
        .collect();
    let carousels = if mode.is_none() {
        // Legacy combined manual jobs retain their original contract.
        prepare_daily_carousels(transaction, user, &wanted, now, revision > 1).await?
    } else {
        Vec::new()
    };
    if mode.is_none() && revision > 1 && carousels.iter().all(|c| c.items.is_empty()) {
        return Ok(());
    }
    let mut archives = Vec::new();
    let mut items = Vec::new();
    for carousel in &carousels {
        archives.push(serde_json::json!({
            "seed_kind": carousel.seed_kind, "seed_id": carousel.seed_id,
            "start": items.len(), "count": carousel.items.len(),
        }));
        items.extend(carousel.items.iter().map(|item| {
            crate::recommendations::collections::storage::RunItem {
                recording_id: item.recording_id.clone(),
                release_id: item.release_id.clone(),
                home_position: None,
                scoring_source: item.scoring_source.clone(),
            }
        }));
    }
    let archived = if items.is_empty() {
        Vec::new()
    } else {
        vec![PreparedRun {
            series_id: None,
            kind: "radio_seeds",
            slot: archive_slot,
            template_id: None,
            title_vars: Some(serde_json::json!({"carousels": archives})),
            state: "ready",
            profile_version: crate::recommendations::generation::profile_revision(
                transaction,
                user,
            )
            .await?,
            policy: None,
            items,
        }]
    };
    let inputs = if archived.is_empty() {
        None
    } else {
        Some(publication_inputs(transaction, &archived).await?)
    };
    for (id, seed_kind, seed_id) in &existing {
        if !wanted.contains(&(seed_kind.clone(), seed_id.clone())) {
            sqlx::query("UPDATE radio_stations SET daily_visible=0 WHERE id=? AND source='daily'")
                .bind(id)
                .execute(&mut *transaction)
                .await?;
            sqlx::query(
                "DELETE FROM radio_stations WHERE id=?1 AND source='daily'
                 AND NOT EXISTS(SELECT 1 FROM recommendation_streams WHERE station_id=?1)
                 AND NOT EXISTS(SELECT 1 FROM radio_station_snapshots WHERE station_id=?1)",
            )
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
             ON CONFLICT (user_id, seed_kind, seed_id) DO UPDATE SET daily_visible=1
             WHERE radio_stations.source='daily'",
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
    publish_daily_carousels(transaction, user, now, carousels).await?;
    if let Some(inputs) = inputs {
        publish(transaction, user, revision, now, archived, inputs).await?;
    }
    Ok(())
}

use std::collections::HashMap;

use jiff::{civil::Date, Span};
use sqlx::SqliteConnection;

use super::storage::{PreparedRun, RunItem};
use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::config::WEEKLY_WINDOW_DAYS;
use crate::recommendations::pipeline::{self, Pool, ScoringSource, WEEKLY_TARGET};

#[derive(sqlx::FromRow)]
struct Release {
    group_id: String,
    release_id: String,
    release_date: String,
    first_date: String,
    recording_id: String,
    lead_artist: Option<String>,
    artist_tags: String,
    verified: bool,
}

pub(super) fn window(slot: &str) -> Result<(String, String), AuthFailure> {
    let today: Date = slot.parse().map_err(|_| AuthFailure::Unavailable)?;
    let from = today
        .checked_sub(Span::new().days(WEEKLY_WINDOW_DAYS))
        .map_err(|_| AuthFailure::Unavailable)?;
    Ok((from.to_string(), today.to_string()))
}

pub(crate) async fn prepare_weekly(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &Pool,
    slot: &str,
) -> Result<Option<PreparedRun>, AuthFailure> {
    let (from, today) = window(slot)?;
    let candidates: Vec<Release> = sqlx::query_as(
        "WITH editions AS (
            SELECT g.id AS group_id, r.id AS release_id, g.first_date, r.release_date,
                EXISTS(SELECT 1 FROM catalog_external_ids e WHERE e.release_group_id = g.id) AS verified,
                (SELECT t.recording_id FROM release_tracks t
                 JOIN recordings rec ON rec.id = t.recording_id AND rec.merged_to IS NULL
                 WHERE t.release_id = r.id ORDER BY t.disc, t.position LIMIT 1) AS recording_id
            FROM release_groups g JOIN releases r ON r.group_id = g.id
            WHERE g.date_precision = 'day' AND g.first_date BETWEEN ? AND ?
                AND g.type IN ('album', 'ep', 'single')
                AND r.date_precision = 'day' AND r.release_date = g.first_date
         ), chosen AS (
            SELECT e.*, row_number() OVER (PARTITION BY group_id
                ORDER BY e.release_id) AS edition
            FROM editions e WHERE e.recording_id IS NOT NULL
         ), leaders AS (
            SELECT c.*, coalesce(
                (SELECT a.artist_id FROM release_credits a WHERE a.release_id = c.release_id ORDER BY a.position LIMIT 1),
                (SELECT a.artist_id FROM recording_credits a WHERE a.recording_id = c.recording_id
                     AND a.role = 'credited' ORDER BY a.position LIMIT 1)
            ) AS lead_artist
            FROM chosen c WHERE c.edition = 1
         )
         SELECT l.*, (SELECT json_group_object(t.tag, t.weight) FROM artist_tags t
                       WHERE t.artist_id = l.lead_artist) AS artist_tags
         FROM leaders l
         WHERE NOT EXISTS (SELECT 1 FROM recommendation_disliked_releases d
                           WHERE d.user_id = ? AND d.release_id = l.release_id)
         ORDER BY l.first_date DESC, l.group_id LIMIT 1000",
    )
    .bind(from).bind(today).bind(&account.user_id)
    .fetch_all(&mut *db).await?;
    let dated_candidates = candidates.len();
    let day = pipeline::days_from_date(slot).ok_or(AuthFailure::Unavailable)?;
    let with_audio = pool
        .candidates
        .iter()
        .map(|item| (item.id.as_str(), item))
        .collect::<HashMap<_, _>>();
    let calibration = pipeline::Calibration::measure(&pool.candidates, None);
    let personalized = pool.has_taste(&calibration);
    let mut ranked = Vec::new();
    for candidate in candidates {
        if candidate.release_date != candidate.first_date
            || candidate.first_date.parse::<Date>().is_err()
        {
            continue;
        }
        let tags =
            serde_json::from_str(&candidate.artist_tags).map_err(|_| AuthFailure::Unavailable)?;
        let affinity = pool.release_affinity(candidate.lead_artist.as_ref());
        let tags = pool
            .release_similarity(&tags)
            .filter(|value| *value >= 0.08);
        let audio_item = with_audio.get(candidate.recording_id.as_str());
        let audio = audio_item.and_then(|item| calibration.cluster_support(item));
        let similarity = tags.into_iter().chain(audio).reduce(f64::max);
        if personalized && affinity.is_none_or(|value| value <= 0.0) && similarity.is_none() {
            continue;
        }
        let source = match (audio, tags, audio_item) {
            (Some(acoustic), tag, Some(item)) if tag.is_none_or(|t| acoustic >= t) => {
                item.scoring_source.clone()
            }
            (_, Some(_), _) => ScoringSource::Tags,
            _ => ScoringSource::Metadata,
        };
        let age = day
            - pipeline::days_from_date(&candidate.first_date).ok_or(AuthFailure::Unavailable)?;
        let freshness = 1.0 - age as f64 / (WEEKLY_WINDOW_DAYS + 1) as f64;
        let confidence = if candidate.verified { 1.0 } else { 0.6 };
        let mut score = 0.15 * freshness + 0.10 * confidence;
        let mut total = 0.25;
        for (value, weight) in [(affinity, 0.55), (similarity, 0.20)] {
            if let Some(value) = value {
                score += value * weight;
                total += weight;
            }
        }
        ranked.push((candidate, score / total, source));
    }
    ranked.sort_by(|(a, left, _), (b, right, _)| {
        right
            .total_cmp(left)
            .then_with(|| {
                pipeline::seed_hash(&account.user_id, slot, &a.group_id).cmp(&pipeline::seed_hash(
                    &account.user_id,
                    slot,
                    &b.group_id,
                ))
            })
            .then_with(|| a.group_id.cmp(&b.group_id))
    });
    let (_, overrides) = crate::recommendations::settings::read(db).await?;
    let target = overrides.map_or(WEEKLY_TARGET, |policy| usize::from(policy.weekly_home_size));
    let selected = home_positions(&ranked, target);
    let items = ranked
        .iter()
        .enumerate()
        .map(|(index, (release, _, scoring_source))| RunItem {
            recording_id: release.recording_id.clone(),
            release_id: Some(release.release_id.clone()),
            home_position: selected.get(&index).copied(),
            scoring_source: scoring_source.clone(),
        })
        .collect::<Vec<_>>();
    if items.is_empty() {
        let retained =
            super::storage::has_healthy_run(db, &account.user_id, "weekly_releases").await?;
        eprintln!(
            "{}",
            serde_json::json!({
                "event": "weekly_releases_empty",
                "dated_candidates": dated_candidates,
                "personalized": personalized,
                "previous_preserved": retained,
            })
        );
        if retained {
            return Ok(None);
        }
    }
    let state = match items.len() {
        0 => "stale",
        len if len < target => "partial",
        _ => "ready",
    };
    Ok(Some(PreparedRun {
        series_id: None,
        kind: "weekly_releases",
        slot: slot.into(),
        template_id: None,
        title_vars: None,
        state,
        profile_version: pool.profile_version,
        policy: Some(
            serde_json::json!({"freshness_window_days": WEEKLY_WINDOW_DAYS + 1, "home_size": target}),
        ),
        items,
    }))
}

fn home_positions(ranked: &[(Release, f64, ScoringSource)], target: usize) -> HashMap<usize, i64> {
    let mut chosen = HashMap::new();
    let mut skipped = Vec::new();
    let mut artists: HashMap<&str, usize> = HashMap::new();
    for (index, (release, _, _)) in ranked.iter().enumerate() {
        if chosen.len() == target {
            break;
        }
        if let Some(artist) = release.lead_artist.as_deref() {
            let count = artists.entry(artist).or_default();
            if *count >= 2 {
                skipped.push(index);
                continue;
            }
            *count += 1;
        }
        chosen.insert(index, chosen.len() as i64);
    }
    for i in skipped.into_iter().take(target - chosen.len()) {
        chosen.insert(i, chosen.len() as i64);
    }
    chosen
}

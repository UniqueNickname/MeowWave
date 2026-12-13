use std::collections::HashMap;

use jiff::{civil::Date, Span};
use sqlx::SqliteConnection;

use super::storage::{insert_run, RunItem};
use crate::auth::{ActiveAccount, AuthFailure};
use crate::recommendations::config::WEEKLY_WINDOW_DAYS;
use crate::recommendations::pipeline::{self, Pool, ScoringSource, WEEKLY_TARGET};

#[derive(sqlx::FromRow)]
struct Release {
    group_id: String,
    release_id: String,
    first_date: String,
    recording_id: String,
    lead_artist: Option<String>,
    artist_tags: String,
    verified: bool,
}

pub(super) async fn current_run(
    db: &mut SqliteConnection,
    user: &str,
    slot: &str,
    now: i64,
) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM recommendation_runs run JOIN recommendation_release_revision r
            ON r.singleton = 1 AND r.revision = run.release_catalog_revision
         WHERE run.user_id = ? AND run.kind = 'weekly_releases' AND run.slot = ?
           AND (run.published_at > ? OR EXISTS (
               SELECT 1 FROM recommendation_run_items i WHERE i.run_id = run.id)))",
    )
    .bind(user)
    .bind(slot)
    .bind(now - 900_000)
    .fetch_one(db)
    .await?)
}

pub(super) fn window(slot: &str) -> Result<(String, String), AuthFailure> {
    let today: Date = slot.parse().map_err(|_| AuthFailure::Unavailable)?;
    let from = today
        .checked_sub(Span::new().days(WEEKLY_WINDOW_DAYS))
        .map_err(|_| AuthFailure::Unavailable)?;
    Ok((from.to_string(), today.to_string()))
}

pub(crate) async fn publish_weekly(
    db: &mut SqliteConnection,
    account: &ActiveAccount,
    pool: &Pool,
    slot: &str,
    now: i64,
) -> Result<(), AuthFailure> {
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
         ), chosen AS (
            SELECT e.*, row_number() OVER (PARTITION BY group_id
                ORDER BY e.release_date IS NOT e.first_date, e.release_date ASC NULLS LAST,
                         e.release_id) AS edition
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
         FROM leaders l",
    )
    .bind(from).bind(today)
    .fetch_all(&mut *db).await?;
    let day = pipeline::days_from_date(slot).ok_or(AuthFailure::Unavailable)?;
    let mut ranked = Vec::new();
    for candidate in candidates {
        if candidate.first_date.parse::<Date>().is_err() {
            continue;
        }
        let tags =
            serde_json::from_str(&candidate.artist_tags).map_err(|_| AuthFailure::Unavailable)?;
        let affinity = pool.release_affinity(candidate.lead_artist.as_ref());
        let similarity = pool.release_similarity(&tags);
        let age = day
            - pipeline::days_from_date(&candidate.first_date).ok_or(AuthFailure::Unavailable)?;
        let freshness = 1.0 - age as f64 / 7.0;
        let confidence = if candidate.verified { 1.0 } else { 0.6 };
        let mut score = 0.15 * freshness + 0.10 * confidence;
        let mut total = 0.25;
        for (value, weight) in [(affinity, 0.55), (similarity, 0.20)] {
            if let Some(value) = value {
                score += value * weight;
                total += weight;
            }
        }
        ranked.push((candidate, score / total));
    }
    ranked.sort_by(|(a, left), (b, right)| right.total_cmp(left).then(a.group_id.cmp(&b.group_id)));
    let selected = home_positions(&ranked, &account.user_id, slot);
    let items = ranked
        .iter()
        .enumerate()
        .map(|(index, (release, _))| RunItem {
            recording_id: &release.recording_id,
            release_id: Some(&release.release_id),
            home_position: selected.get(&index).copied(),
            scoring_source: &ScoringSource::Metadata,
        })
        .collect::<Vec<_>>();
    let state = match items.len() {
        0 => "stale",
        len if len < WEEKLY_TARGET => "partial",
        _ => "ready",
    };
    insert_run(
        db,
        account,
        pool,
        "weekly_releases",
        slot,
        None,
        None,
        state,
        &items,
        now,
    )
    .await?;
    sqlx::query(
        "UPDATE recommendation_runs SET release_catalog_revision = (SELECT revision FROM recommendation_release_revision WHERE singleton = 1)
         WHERE user_id = ? AND kind = 'weekly_releases' AND slot = ?",
    )
    .bind(&account.user_id).bind(slot).execute(db).await?;
    Ok(())
}

fn home_positions(ranked: &[(Release, f64)], user: &str, slot: &str) -> HashMap<usize, i64> {
    let mut sample = ranked.iter().take(30).enumerate().collect::<Vec<_>>();
    sample
        .sort_by_cached_key(|(_, (release, _))| pipeline::seed_hash(user, slot, &release.group_id));
    let mut chosen = HashMap::new();
    let mut skipped = Vec::new();
    let mut artists: HashMap<&str, usize> = HashMap::new();
    for (index, (release, _)) in sample {
        if chosen.len() == WEEKLY_TARGET {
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
    for i in skipped.into_iter().take(WEEKLY_TARGET - chosen.len()) {
        chosen.insert(i, chosen.len() as i64);
    }
    chosen
}

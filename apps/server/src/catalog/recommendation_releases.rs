use jiff::{civil::Date, Span};
use uuid::Uuid;

use super::{release_import, Catalog};
use crate::auth::{now_ms, AuthFailure};
use crate::metadata::release_discovery::ReleaseGroupResult;

pub(super) mod deezer;

const RETRY_MS: i64 = 900_000;
const RELEASES_PER_RUN: usize = 2;

// On startup, an eligible account without a usable current snapshot may have
// missed discovery while the server was offline, even if refresh deadlines
// from an earlier empty/provider-incomplete result are still in the future.
pub(super) async fn recover_missing(
    database: &sqlx::SqlitePool,
    now: i64,
) -> Result<(), AuthFailure> {
    let mut tx = database.begin_with("BEGIN IMMEDIATE").await?;
    let slots = crate::recommendations::current_slots(&mut tx, now).await?;
    let missing: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM users u
         JOIN recommendation_readiness ready ON ready.id=u.id
         WHERE u.status='active' AND (ready.has_signals OR ready.created_at<=?1-86400000)
           AND NOT EXISTS (SELECT 1 FROM recommendation_runs r
             JOIN recommendation_run_items i ON i.run_id=r.id
             WHERE r.user_id=u.id AND r.kind='weekly_releases' AND r.slot=?2
               AND r.state IN ('ready','partial')))",
    )
    .bind(now)
    .bind(slots.weekly)
    .fetch_one(&mut *tx)
    .await?;
    if missing {
        sqlx::raw_sql(
            "UPDATE recommendation_release_artist_refresh SET refresh_after=0;
             UPDATE recommendation_deezer_release_refresh SET refresh_after=0;",
        )
        .execute(&mut *tx)
        .await?;
        eprintln!("Recommendation releases: recovering missing current snapshots");
    }
    tx.commit().await?;
    Ok(())
}

pub(super) async fn refresh(catalog: &Catalog) -> Result<(), AuthFailure> {
    let Some(provider) = catalog
        .metadata
        .as_ref()
        .filter(|p| p.ready_for_background())
    else {
        return Ok(());
    };
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<(String, String)> = sqlx::query_as(
        "WITH raw_interest(user_id, artist_id) AS (
            SELECT f.user_id, f.entity_id FROM followed_artists f JOIN users u ON u.id = f.user_id
            WHERE f.active = 1 AND u.status = 'active'
            UNION
            SELECT l.user_id, c.artist_id FROM likes l JOIN users u ON u.id = l.user_id
            JOIN recommendation_credits c ON c.recording_id = l.entity_id
            WHERE l.active = 1 AND c.role = 'credited' AND u.status = 'active'
            UNION
            SELECT p.user_id, json_extract(a.value,'$.id') FROM taste_profiles p
            JOIN users u ON u.id = p.user_id, json_each(p.profile, '$.short.artists') a
            WHERE p.valid_until > ?1 AND u.status = 'active' AND json_extract(a.value, '$.weight') > 0
            UNION
            SELECT p.user_id, json_extract(a.value,'$.id') FROM taste_profiles p
            JOIN users u ON u.id=p.user_id, json_each(p.profile,'$.long.artists') a
            WHERE p.valid_until>?1 AND u.status='active' AND json_extract(a.value,'$.weight')>0
            UNION
            SELECT p.user_id, c.artist_id FROM playback_attempts p JOIN users u ON u.id=p.user_id
            JOIN recommendation_credits c ON c.recording_id=p.recording_id
            WHERE u.status='active' AND p.qualified=1 AND p.terminal IS NOT 'skip'
              AND p.started_at>?1-7776000000 AND c.role='credited'
            UNION
            SELECT a.user_id, c.artist_id FROM saved_albums a JOIN users u ON u.id=a.user_id
            JOIN releases r ON r.group_id=a.entity_id JOIN release_tracks t ON t.release_id=r.id
            JOIN recommendation_credits c ON c.recording_id=t.recording_id
            WHERE a.active=1 AND u.status='active' AND c.role='credited'
            UNION
            SELECT a.user_id, c.artist_id FROM device_availability a JOIN users u ON u.id=a.user_id
            JOIN devices d ON d.id=a.device_id AND d.user_id=a.user_id
            JOIN recommendation_credits c ON c.recording_id=a.recording_id
            WHERE a.state='available' AND d.revoked_at IS NULL
              AND u.status='active' AND c.role='credited'
         ), interest AS (
            SELECT i.user_id, i.artist_id FROM raw_interest i
            WHERE NOT EXISTS (SELECT 1 FROM disliked_artists d
                              WHERE d.user_id = i.user_id AND d.artist_id = i.artist_id)
         ), seeds(user_id, artist_id, priority) AS (
            SELECT user_id, artist_id, 0 FROM interest
            UNION
            SELECT i.user_id, e.related_artist_id, 1 FROM interest i
                JOIN recommendation_artist_relations e ON e.artist_id = i.artist_id
            UNION
            SELECT i.user_id, other.artist_id, 2 FROM interest i
                JOIN artist_tags t ON t.artist_id = i.artist_id
                JOIN artist_tags other ON other.tag = t.tag AND other.artist_id <> i.artist_id
                WHERE t.weight >= 0.5 AND other.weight >= 0.5
         )
         SELECT e.artist_id, e.external_id FROM seeds s
         JOIN catalog_external_ids e ON e.artist_id = s.artist_id AND e.provider = 'musicbrainz' AND e.entity_kind = 'artist'
         LEFT JOIN recommendation_release_artist_refresh f ON f.artist_id = s.artist_id
         WHERE coalesce(f.refresh_after, 0) <= ?1
           AND NOT EXISTS (SELECT 1 FROM disliked_artists d
                           WHERE d.user_id = s.user_id AND d.artist_id = s.artist_id)
         GROUP BY e.artist_id, e.external_id
         ORDER BY min(s.priority), min(f.refresh_after), e.artist_id LIMIT 1",
    )
    .bind(now).fetch_optional(&catalog.database).await?;
    let Some((id, mbid)) = seed else {
        return Ok(());
    };
    let slots = {
        let mut connection = catalog.database.acquire().await?;
        crate::recommendations::current_slots(&mut connection, now).await?
    };
    let today: Date = slots.weekly.parse().map_err(|_| AuthFailure::Unavailable)?;
    let from = today
        .checked_sub(Span::new().days(6))
        .map_err(|_| AuthFailure::Unavailable)?;
    let artist = Uuid::parse_str(&mbid).map_err(|_| AuthFailure::Unavailable)?;
    let result = provider.new_release_groups(artist, from, today).await;
    let groups = result
        .ok()
        .filter(|result| !result.stale)
        .and_then(|result| result.data);
    let mut next = now + RETRY_MS;
    if let Some(page) = groups {
        let mut requests = 0;
        next = slots.daily_next_at;
        for result in page.groups {
            let Some((first, edition)) = choose_edition(&result, from, today) else {
                continue;
            };
            let existing: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM catalog_external_ids
                 WHERE entity_kind = 'release' AND external_id = ?)",
            )
            .bind(edition.to_string())
            .fetch_one(&catalog.database)
            .await?;
            if existing {
                continue;
            }
            if requests == RELEASES_PER_RUN {
                next = now + RETRY_MS;
                break;
            }
            requests += 1;
            let release = match provider.official_release(edition).await {
                Ok(Some(release)) => release,
                Ok(None) => continue,
                Err(_) => {
                    next = now + RETRY_MS;
                    break;
                }
            };
            let mut release = release;
            let Some(group) = release
                .release_group
                .as_mut()
                .filter(|g| g.id == result.group.id)
            else {
                continue;
            };
            if group
                .first_release_date
                .as_ref()
                .is_some_and(|date| date != &first)
            {
                continue;
            }
            group.first_release_date = Some(first.clone());
            let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
            match release_import::import(&mut tx, &release).await {
                Ok(_) => {
                    sqlx::query(
                        "UPDATE release_groups SET first_date = ?1, date_precision = 'day'
                         WHERE id = (SELECT release_group_id FROM catalog_external_ids
                             WHERE provider = 'musicbrainz' AND entity_kind = 'release_group' AND external_id = ?2)
                           AND (first_date IS NULL OR first_date > ?1)",
                    )
                    .bind(first).bind(result.group.id.to_string()).execute(&mut *tx).await?;
                    tx.commit().await?;
                }
                Err(AuthFailure::Validation) => tx.rollback().await?,
                Err(error) => return Err(error),
            }
        }
    }
    sqlx::query(
        "INSERT INTO recommendation_release_artist_refresh VALUES (?, ?)
         ON CONFLICT(artist_id) DO UPDATE SET refresh_after = excluded.refresh_after",
    )
    .bind(id)
    .bind(next)
    .execute(&catalog.database)
    .await?;
    Ok(())
}

fn choose_edition(result: &ReleaseGroupResult, from: Date, today: Date) -> Option<(String, Uuid)> {
    let first = result.group.first_release_date.as_ref()?;
    let day: Date = first.parse().ok()?;
    if !(from..=today).contains(&day)
        || !matches!(
            result.group.primary_type.as_deref(),
            Some("Album" | "EP" | "Single")
        )
    {
        return None;
    }
    let edition = result
        .releases
        .iter()
        .filter(|edition| {
            edition
                .status
                .as_deref()
                .is_none_or(|status| status == "Official")
        })
        .min_by_key(|edition| {
            (
                edition.date.as_ref() != Some(first),
                edition.date.is_none(),
                &edition.date,
                edition.id,
            )
        })?;
    Some((first.clone(), edition.id))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prefers_an_official_original_edition() {
        let group = serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4(), "title": "Original", "primary-type": "EP",
            "first-release-date": "2026-12-11",
            "releases": [
                {"id": Uuid::new_v4(), "date": "2026-12-11", "status": "Bootleg"},
                {"id": Uuid::new_v4(), "date": "2026-12-12", "status": "Official"},
                {"id": Uuid::nil(), "date": "2026-12-11", "status": "Official"}
            ],
        }))
        .unwrap();
        let from = "2026-12-06".parse().unwrap();
        let today = "2026-12-12".parse().unwrap();
        assert_eq!(
            choose_edition(&group, from, today),
            Some(("2026-12-11".into(), Uuid::nil()))
        );
    }
}

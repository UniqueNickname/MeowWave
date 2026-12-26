use jiff::{civil::Date, Span};
use uuid::Uuid;

use super::{daily_discovery::weekly::ReleasePass, release_import, Catalog};
use crate::auth::{now_ms, AuthFailure};
use crate::metadata::release_discovery::ReleaseGroupResult;

pub(super) mod deezer;

const RETRY_MS: i64 = 900_000;
const RELEASES_PER_RUN: usize = 2;

pub(super) async fn refresh(catalog: &Catalog, pass: &ReleasePass) -> Result<bool, AuthFailure> {
    let Some(provider) = catalog.metadata.as_ref() else {
        return Ok(false);
    };
    if !provider.available_for_background().await {
        return Ok(false);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<(String, String)> = sqlx::query_as(
        "WITH raw_interest(user_id, artist_id) AS (
            SELECT f.user_id, f.entity_id FROM canonical_followed_artists f JOIN users u ON u.id = f.user_id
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
         WHERE (coalesce(f.refresh_after, 0) <= ?1
             OR (?2 IS NOT NULL AND f.last_complete=1 AND f.last_attempt_at<?2))
           AND NOT EXISTS (SELECT 1 FROM disliked_artists d
                           WHERE d.user_id = s.user_id AND d.artist_id = s.artist_id)
         GROUP BY e.artist_id, e.external_id
         ORDER BY min(s.priority), min(coalesce(f.last_attempt_at,0)), e.artist_id LIMIT 1",
    )
    .bind(now).bind(pass.manual_cutoff()).fetch_optional(&catalog.database).await?;
    let Some((id, mbid)) = seed else {
        return Ok(false);
    };
    let today: Date = pass.slot.parse().map_err(|_| AuthFailure::Unavailable)?;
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
        next = pass.next_at;
        for result in page.groups {
            let Some((first, edition)) = choose_edition(&result, from, today) else {
                continue;
            };
            let existing: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM catalog_external_ids
                 WHERE provider='musicbrainz' AND entity_kind='release' AND external_id=? AND verified=1)",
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
            // The search result names a lead, not permission to attach an
            // unrelated edition. The fetched authority must credit this artist.
            if !release
                .artist_credit
                .iter()
                .any(|credit| credit.artist.id == artist)
                && !release
                    .media
                    .iter()
                    .flat_map(|disc| &disc.tracks)
                    .any(|track| {
                        track
                            .artist_credit
                            .iter()
                            .chain(&track.recording.artist_credit)
                            .any(|credit| credit.artist.id == artist)
                    })
            {
                continue;
            }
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
                Ok(_) => tx.commit().await?,
                Err(AuthFailure::Validation) => tx.rollback().await?,
                Err(error) => return Err(error),
            }
        }
    }
    sqlx::query(
        "INSERT INTO recommendation_release_artist_refresh(artist_id,refresh_after,last_attempt_at,last_complete) VALUES (?,?,?,?)
         ON CONFLICT(artist_id) DO UPDATE SET refresh_after=excluded.refresh_after,
             last_attempt_at=excluded.last_attempt_at,last_complete=excluded.last_complete",
    )
    .bind(id)
    .bind(next)
    .bind(now.max(pass.started_at))
    .bind(next == pass.next_at)
    .execute(&catalog.database)
    .await?;
    Ok(true)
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
mod tests;

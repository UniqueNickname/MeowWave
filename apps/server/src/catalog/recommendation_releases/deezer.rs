//! Supplement MusicBrainz with provider-dated releases of known Deezer artists.
use jiff::{civil::Date, Span};
use sqlx::SqliteConnection;

use crate::{
    auth::{now_ms, AuthFailure},
    catalog::{
        album_identity, daily_discovery::weekly::ReleasePass, recommendation_artists, release_sync,
        search_key, Catalog,
    },
    metadata::deezer::{DiscoveryArtist, DiscoveryQuery, DiscoveryResult, Scope},
};

const RETRY_MS: i64 = 900_000;
const RELEASES_PER_RUN: usize = 2;

pub(in crate::catalog) async fn refresh(
    catalog: &Catalog,
    pass: &ReleasePass,
) -> Result<bool, AuthFailure> {
    let Some(provider) = catalog.discovery.as_ref() else {
        return Ok(false);
    };
    if !provider.available_for_background().await {
        return Ok(false);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<(String, String, String, Option<String>)> = sqlx::query_as(
        "WITH raw_interest(user_id, artist_id) AS (
            SELECT f.user_id, f.entity_id FROM canonical_followed_artists f JOIN users u ON u.id=f.user_id
            WHERE f.active=1 AND u.status='active'
            UNION
            SELECT l.user_id, c.artist_id FROM likes l JOIN users u ON u.id=l.user_id
            JOIN recommendation_credits c ON c.recording_id=l.entity_id
            WHERE l.active=1 AND c.role='credited' AND u.status='active'
            UNION
            SELECT p.user_id, json_extract(a.value,'$.id') FROM taste_profiles p
            JOIN users u ON u.id=p.user_id, json_each(p.profile,'$.short.artists') a
            WHERE p.valid_until>?1 AND u.status='active' AND json_extract(a.value,'$.weight')>0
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
            JOIN recommendation_artist_relations e ON e.artist_id=i.artist_id
         )
         SELECT a.id,d.discovery_id,a.name,d.artwork FROM seeds s
         JOIN artists a ON a.id=s.artist_id
         JOIN canonical_discovery_artist_identities d ON d.artist_id=a.id
            AND d.discovery_id NOT GLOB '*[^0-9]*'
         LEFT JOIN recommendation_deezer_release_refresh f ON f.artist_id=a.id
         WHERE (coalesce(f.refresh_after, 0) <= ?1
             OR (?2 IS NOT NULL AND f.last_complete=1 AND f.last_attempt_at<?2))
           AND NOT EXISTS (SELECT 1 FROM disliked_artists d
                           WHERE d.user_id = s.user_id AND d.artist_id = s.artist_id)
         GROUP BY a.id ORDER BY min(s.priority),min(coalesce(f.last_attempt_at,0)),a.id LIMIT 1",
    )
    .bind(now)
    .bind(pass.manual_cutoff())
    .fetch_optional(&catalog.database)
    .await?;
    let Some((id, provider_id, name, artwork)) = seed else {
        return Ok(false);
    };
    let today: Date = pass.slot.parse().map_err(|_| AuthFailure::Unavailable)?;
    let from = today
        .checked_sub(Span::new().days(6))
        .map_err(|_| AuthFailure::Unavailable)?;
    let artist = DiscoveryArtist {
        id: provider_id,
        name,
        artwork,
        release_count: None,
    };
    let mut next = now + RETRY_MS;
    if let Ok(albums) = provider.recent_artist_releases(&artist).await {
        next = pass.next_at;
        let mut requested = 0;
        for album in albums {
            if !album.release_date.as_deref().is_some_and(|date| {
                date.parse::<Date>()
                    .is_ok_and(|day| (from..=today).contains(&day))
            }) || !matches!(
                album.release_type.as_deref(),
                Some("album" | "ep" | "single")
            ) {
                continue;
            }
            let known: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM discovery_album_identities d
                 JOIN releases r ON r.id=d.release_id
                 JOIN release_groups g ON g.id=r.group_id
                 JOIN release_tracks t ON t.release_id=d.release_id
                 WHERE d.discovery_id=? AND g.date_precision='day' AND g.first_date IS NOT NULL
                   AND r.date_precision='day' AND r.release_date IS NOT NULL)",
            )
            .bind(&album.id)
            .fetch_one(&catalog.database)
            .await?;
            if known {
                continue;
            }
            if requested == RELEASES_PER_RUN {
                next = now + RETRY_MS;
                break;
            }
            requested += 1;
            let data = provider
                .discover(DiscoveryQuery {
                    q: None,
                    scope: Scope::Release,
                    id: Some(album.id),
                    offset: 0,
                })
                .await;
            match data {
                Ok(data) => {
                    if data.partial || data.tracks.is_empty() {
                        next = now + RETRY_MS;
                        continue;
                    }
                    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
                    if store(&mut tx, &artist.id, data, from, today, now).await? {
                        tx.commit().await?;
                    } else {
                        tx.rollback().await?;
                    }
                }
                Err(_) => {
                    next = now + RETRY_MS;
                    break;
                }
            }
        }
    }
    sqlx::query(
        "INSERT INTO recommendation_deezer_release_refresh(artist_id,refresh_after,last_attempt_at,last_complete) VALUES (?,?,?,?)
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

async fn store(
    db: &mut SqliteConnection,
    provider_artist: &str,
    data: DiscoveryResult,
    from: Date,
    today: Date,
    now: i64,
) -> Result<bool, AuthFailure> {
    if data.partial || data.tracks.is_empty() || data.tracks.len() > 500 {
        return Ok(false);
    }
    let Some(album) = data.albums.into_iter().next() else {
        return Ok(false);
    };
    if album
        .artist
        .as_ref()
        .is_none_or(|artist| artist.id != provider_artist)
        || !matches!(
            album.release_type.as_deref(),
            Some("album" | "ep" | "single")
        )
    {
        return Ok(false);
    }
    let Some(date) = album.release_date.as_deref() else {
        return Ok(false);
    };
    if !date
        .parse::<Date>()
        .is_ok_and(|day| (from..=today).contains(&day))
    {
        return Ok(false);
    }
    // A provider edition date alone cannot supersede a known earlier release.
    // Avoid publishing another edition of a known title/artist as a new group.
    let duplicate: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM release_groups g JOIN releases r ON r.group_id=g.id
         JOIN release_credits c ON c.release_id=r.id
         JOIN discovery_artist_identities a ON a.artist_id=c.artist_id
         WHERE a.discovery_id=? AND g.sort_key=? AND g.first_date<=?
         AND NOT EXISTS(SELECT 1 FROM discovery_album_identities d
                        WHERE d.release_id=r.id AND d.discovery_id=?))",
    )
    .bind(provider_artist)
    .bind(search_key(&album.title))
    .bind(date)
    .bind(&album.id)
    .fetch_one(&mut *db)
    .await?;
    if duplicate {
        return Ok(false);
    }
    let date = date.to_owned();
    let release = album_identity::import(db, album).await?;
    let id = release["id"].as_str().ok_or(AuthFailure::Unavailable)?;
    let protected: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM admin_catalog_entities e JOIN releases r ON r.id=?1
         WHERE (e.kind='release' AND e.entity_id=r.id)
            OR (e.kind='release_group' AND e.entity_id=r.group_id))",
    )
    .bind(id)
    .fetch_one(&mut *db)
    .await?;
    if protected {
        return Ok(false);
    }
    let updated = sqlx::query(
        "UPDATE release_groups SET first_date=?1,date_precision='day'
         WHERE id=(SELECT group_id FROM releases WHERE id=?2)
           AND (first_date IS NULL OR date_precision<>'day')",
    )
    .bind(&date)
    .bind(id)
    .execute(&mut *db)
    .await?;
    // A group can already have an exact first date while its edition still
    // has an unknown/month-only date. Repair the two fields independently,
    // without replacing a confirmed earlier release or edition date.
    let edition_updated = sqlx::query(
        "UPDATE releases SET release_date=?1,date_precision='day',revision=revision+1
         WHERE id=?2 AND (release_date IS NULL OR date_precision<>'day')",
    )
    .bind(&date)
    .bind(id)
    .execute(&mut *db)
    .await?;
    if updated.rows_affected() > 0 || edition_updated.rows_affected() > 0 {
        release_sync::publish(db, id, now).await?;
    }
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM release_tracks WHERE release_id=?")
        .bind(id)
        .fetch_one(&mut *db)
        .await?;
    if count > 0 {
        return Ok(true);
    }
    for (index, track) in data.tracks.into_iter().enumerate() {
        let recording = recommendation_artists::discovery_recording_id(&track.id);
        recommendation_artists::import_recording(db, track, now).await?;
        let canonical = crate::catalog::resolve_track(db, &recording)
            .await?
            .ok_or(AuthFailure::TrackNotFound)?;
        sqlx::query("INSERT INTO release_tracks VALUES (?,1,?,?)")
            .bind(id)
            .bind(index as i64 + 1)
            .bind(canonical.id.to_string())
            .execute(&mut *db)
            .await?;
    }
    sqlx::query("UPDATE releases SET revision=revision+1 WHERE id=?")
        .bind(id)
        .execute(&mut *db)
        .await?;
    release_sync::publish(db, id, now).await?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryTrack};

    #[tokio::test]
    async fn repairs_an_incomplete_edition_date_even_when_group_date_is_already_known() {
        let directory = tempfile::tempdir().unwrap();
        let db = crate::open_database(&directory.path().join("release-date.sqlite"))
            .await
            .unwrap();
        let artist = DiscoveryArtist {
            id: "12345".into(),
            name: "Synthetic artist".into(),
            artwork: None,
            release_count: None,
        };
        let album = DiscoveryAlbum {
            import_track_count: Some(1),
            id: "23456".into(),
            title: "Synthetic release".into(),
            artist: Some(artist.clone()),
            artwork: None,
            release_date: Some("2026-12-26".into()),
            release_type: Some("single".into()),
        };
        let data = DiscoveryResult {
            albums: vec![album.clone()],
            tracks: vec![DiscoveryTrack {
                id: "34567".into(),
                title: "Synthetic track".into(),
                artist,
                contributors: None,
                album: Some(album),
                duration_ms: 120_000,
                explicit: None,
                search_aliases: None,
            }],
            ..Default::default()
        };
        let from = "2026-12-20".parse().unwrap();
        let today = "2026-12-26".parse().unwrap();
        let mut tx = db.begin_with("BEGIN IMMEDIATE").await.unwrap();
        assert!(store(&mut tx, "12345", data.clone(), from, today, 1)
            .await
            .unwrap());
        sqlx::query("UPDATE releases SET release_date='2026-12-01',date_precision='month'")
            .execute(&mut *tx)
            .await
            .unwrap();
        assert!(store(&mut tx, "12345", data, from, today, 2).await.unwrap());
        let dates: (String, String, String, String) = sqlx::query_as(
            "SELECT g.first_date,g.date_precision,r.release_date,r.date_precision
             FROM releases r JOIN release_groups g ON g.id=r.group_id",
        )
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        assert_eq!(
            dates,
            (
                "2026-12-26".into(),
                "day".into(),
                "2026-12-26".into(),
                "day".into()
            )
        );
        let tracks: i64 = sqlx::query_scalar("SELECT count(*) FROM release_tracks")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(tracks, 1);
    }
}

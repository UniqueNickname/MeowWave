//! Song-specific external recommendations, independent of artist catalog refresh.
use super::{recommendation_artists, Catalog};
use crate::auth::{now_ms, AuthFailure};

type SeedMetadata = (String, Option<i64>, Option<String>, Option<String>);

const DAY_MS: i64 = 86_400_000;
const RETRY_MS: i64 = 900_000;

fn ytm_enabled() -> bool {
    !std::env::var("MEOWWAVE_YTM_RADIO_ENABLED")
        .is_ok_and(|value| matches!(value.to_ascii_lowercase().as_str(), "false" | "0" | "off"))
}

fn enabled(catalog: &Catalog) -> bool {
    catalog.discovery.is_some()
        && (ytm_enabled() || crate::metadata::deezer::Deezer::yandex_enabled())
}

fn ready(provider: &crate::metadata::deezer::Deezer) -> bool {
    (ytm_enabled() && provider.ytm_ready()) || provider.yandex_ready()
}

pub(super) async fn refresh_interest(catalog: &Catalog) -> Result<(), AuthFailure> {
    if !enabled(catalog)
        || !catalog
            .discovery
            .as_ref()
            .is_some_and(|provider| ready(provider) && provider.ready_for_background())
    {
        return Ok(());
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let seed: Option<String> = sqlx::query_scalar(
        "WITH interest(id,priority) AS (
            SELECT entity_id,0 FROM likes WHERE active=1
            UNION SELECT recording_id,1 FROM playback_attempts WHERE qualified=1
                AND terminal IS NOT 'skip' AND started_at > ?1 - 7776000000
            UNION SELECT seed_id,0 FROM radio_stations WHERE seed_kind='recording'
                AND source='user' AND updated_at > ?1 - 86400000
         )
         SELECT r.id FROM interest i JOIN recordings r ON r.id=i.id AND r.merged_to IS NULL
         LEFT JOIN recommendation_track_refresh f ON f.recording_id=r.id
         WHERE coalesce(f.refresh_after,0)<=?1
           AND (EXISTS (SELECT 1 FROM recording_sources s
                        WHERE s.recording_id=r.id AND s.provider='youtube')
             OR EXISTS (SELECT 1 FROM recommendation_credits c
                        WHERE c.recording_id=r.id AND c.role='credited'))
         GROUP BY r.id ORDER BY min(i.priority),min(f.refresh_after),r.id LIMIT 1",
    )
    .bind(now)
    .fetch_optional(&catalog.database)
    .await?;
    if let Some(seed) = seed {
        refresh(catalog, &seed, false).await?;
    }
    Ok(())
}

pub(super) async fn refresh(
    catalog: &Catalog,
    seed: &str,
    manual: bool,
) -> Result<(), AuthFailure> {
    if !enabled(catalog) {
        return Ok(());
    }
    let Some(provider) = catalog.discovery.as_ref() else {
        return Ok(());
    };
    if !ready(provider) {
        return Ok(());
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let row: Option<SeedMetadata> = sqlx::query_as(
        "SELECT r.title,r.duration_ms,
            (SELECT a.name FROM recommendation_credits c JOIN artists a ON a.id=c.artist_id
             WHERE c.recording_id=r.id AND c.role='credited' ORDER BY c.position LIMIT 1),
            (SELECT external_key FROM recording_sources s WHERE s.recording_id=r.id
             AND s.provider='youtube' ORDER BY s.id LIMIT 1)
         FROM recordings r LEFT JOIN recommendation_track_refresh f ON f.recording_id=r.id
         WHERE r.id=?1 AND r.merged_to IS NULL AND (coalesce(f.refresh_after,0)<=?2
             OR (?3 AND NOT EXISTS (SELECT 1 FROM recommendation_track_relations e WHERE e.seed_id=r.id)))",
    )
    .bind(seed)
    .bind(now)
    .bind(manual)
    .fetch_optional(&catalog.database)
    .await?;
    let Some((title, duration, artist, source)) = row else {
        return Ok(());
    };
    if source.is_none() && artist.is_none() {
        return Ok(());
    }
    let hits = provider
        .combined_track_radio(
            ytm_enabled(),
            source.as_deref(),
            artist.as_deref(),
            &title,
            duration.and_then(|ms| u64::try_from(ms).ok()),
        )
        .await;
    let mut count = 0;
    let mut fallback_artist = artist;
    match hits {
        Ok(result) => {
            if fallback_artist.is_none() {
                fallback_artist = result.artist;
            }
            let hits = result.hits;
            let offered = hits.len();
            let mut matched = 0;
            // Resolve in bounded groups, committing each group before fetching the next.
            // If foreground discovery times out, already imported candidates survive.
            for (group, hits) in hits.chunks(3).take(6).enumerate() {
                let (first, second, third) = tokio::join!(
                    resolve(provider, hits.first()),
                    resolve(provider, hits.get(1)),
                    resolve(provider, hits.get(2)),
                );
                let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
                for (index, track) in [first, second, third].into_iter().enumerate() {
                    let Some(track) = track else {
                        continue;
                    };
                    matched += 1;
                    let id = recommendation_artists::discovery_recording_id(&track.id);
                    if id == seed {
                        continue;
                    }
                    recommendation_artists::import_recording(&mut tx, track, now).await?;
                    let result = sqlx::query(
                        "INSERT INTO recommendation_track_relations VALUES (?,?,?)
                     ON CONFLICT(seed_id,candidate_id) DO NOTHING",
                    )
                    .bind(seed)
                    .bind(id)
                    .bind((group * 3 + index) as i64)
                    .execute(&mut *tx)
                    .await?;
                    count += result.rows_affected();
                }
                tx.commit().await?;
            }
            if crate::metadata::debug_enabled() {
                eprintln!("Recommendation discovery: external track radio seed={seed}, offered={offered}, matched={matched}");
            }
        }
        Err(error) => {
            if crate::metadata::debug_enabled() {
                eprintln!(
                    "Recommendation discovery: external track radio seed={seed}, failed: {error}"
                );
            }
        }
    }
    // A source-only recording can lack server credits. A recognized artist
    // from its registered video's metadata can still seed Deezer radio.
    // These are recommendation edges only, not canonical artist claims.
    if artist_missing(catalog, seed).await? {
        if let Some(name) = fallback_artist.as_deref() {
            link_artist_radio(catalog, provider, seed, name, now).await?;
        }
    }
    let existing: i64 =
        sqlx::query_scalar("SELECT count(*) FROM recommendation_track_relations WHERE seed_id=?")
            .bind(seed)
            .fetch_one(&catalog.database)
            .await?;
    let next =
        now_ms().ok_or(AuthFailure::Unavailable)? + if existing >= 8 { DAY_MS } else { RETRY_MS };
    sqlx::query(
        "INSERT INTO recommendation_track_refresh VALUES (?,?)
         ON CONFLICT(recording_id) DO UPDATE SET refresh_after=excluded.refresh_after",
    )
    .bind(seed)
    .bind(next)
    .execute(&catalog.database)
    .await?;
    if crate::metadata::debug_enabled() {
        eprintln!(
            "Recommendation discovery: external track radio radio (new={count}, total={existing})"
        );
    }
    Ok(())
}

async fn resolve(
    provider: &crate::metadata::deezer::Deezer,
    hit: Option<&crate::metadata::deezer::RadioHit>,
) -> Option<crate::metadata::deezer::DiscoveryTrack> {
    provider.resolve_radio_hit(hit?).await
}

async fn artist_missing(catalog: &Catalog, seed: &str) -> Result<bool, AuthFailure> {
    Ok(sqlx::query_scalar(
        "SELECT NOT EXISTS(SELECT 1 FROM recommendation_credits WHERE recording_id=? AND role='credited')",
    )
    .bind(seed)
    .fetch_one(&catalog.database)
    .await?)
}

async fn link_artist_radio(
    catalog: &Catalog,
    provider: &crate::metadata::deezer::Deezer,
    seed: &str,
    name: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    let Some(artist) = recommendation_artists::search_artist(provider, name).await else {
        return Ok(());
    };
    let Ok(data) = provider.artist_radio(&artist).await else {
        return Ok(());
    };
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    for (position, track) in data.tracks.into_iter().enumerate() {
        let id = recommendation_artists::discovery_recording_id(&track.id);
        if id == seed {
            continue;
        }
        recommendation_artists::import_recording(&mut tx, track, now).await?;
        sqlx::query(
            "INSERT INTO recommendation_track_relations VALUES (?,?,?)
             ON CONFLICT(seed_id,candidate_id) DO NOTHING",
        )
        .bind(seed)
        .bind(id)
        .bind(100 + position as i64)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    if crate::metadata::debug_enabled() {
        eprintln!("Recommendation discovery: Deezer fallback linked to seed={seed}");
    }
    Ok(())
}

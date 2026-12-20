//! Recover recommendation seeds independently of the audio provider.
use super::{recommendation_hints, search_key, Catalog};
use crate::{
    auth::AuthFailure,
    metadata::deezer::{DiscoveryQuery, DiscoveryTrack, Scope},
};

pub(super) async fn recover(
    catalog: &Catalog,
    seed: &str,
    discovery_id: Option<&str>,
    artist: Option<&str>,
    user: &str,
) -> Result<(), AuthFailure> {
    if catalog.discovery.is_none() && discovery_id.is_none() {
        return Ok(());
    }
    let row: Option<(String, Option<i64>)> = sqlx::query_as(
        "SELECT title,duration_ms FROM recordings r WHERE id=?
         AND NOT EXISTS(SELECT 1 FROM recording_credits c
                        WHERE c.recording_id=r.id AND c.role='credited')
         AND NOT EXISTS(SELECT 1 FROM recommendation_recording_hints h WHERE h.recording_id=r.id)",
    )
    .bind(seed)
    .fetch_optional(&catalog.database)
    .await?;
    let Some((title, Some(duration))) = row else {
        return Ok(());
    };
    let Ok(duration) = u64::try_from(duration) else {
        return Ok(());
    };
    // A known provider ID is strongest. Never replace a canonical credit or
    // use descriptive matching to merge audio recordings.
    let query = if let Some(id) = discovery_id {
        DiscoveryQuery {
            q: None,
            scope: Scope::Recording,
            id: Some(id.to_owned()),
            offset: 0,
        }
    } else {
        let Some(name) = artist else {
            return recover_cached(catalog, seed, &title, duration).await;
        };
        DiscoveryQuery {
            q: Some(format!("{name} {title}").chars().take(200).collect()),
            scope: Scope::Recording,
            id: None,
            offset: 0,
        }
    };
    let result = tokio::time::timeout(std::time::Duration::from_secs(3), async {
        // Keep the existing background search budget when no provider ID was supplied.
        if discovery_id.is_none() {
            if let Some(provider) = catalog.discovery.as_ref() {
                return provider.discover(query).await;
            }
        }
        super::metadata_api::discovery::resolve(catalog, query).await
    })
    .await;
    if let Ok(Ok(result)) = result {
        let tracks: Vec<_> = result
            .tracks
            .into_iter()
            .filter(|track| {
                discovery_id.is_none_or(|id| track.id == id)
                    && matches(
                        track,
                        &title,
                        duration,
                        if discovery_id.is_some() { None } else { artist },
                    )
            })
            .collect();
        if let Some(track) = unambiguous(tracks) {
            let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
            recommendation_hints::store(&mut tx, seed, track, user).await?;
            tx.commit().await?;
            eprintln!("Recommendation seed: metadata recovered for {seed}");
            return Ok(());
        }
    }
    eprintln!("Recommendation seed: hint could not be verified for {seed}");
    Ok(())
}

fn matches(track: &DiscoveryTrack, title: &str, duration: u64, artist: Option<&str>) -> bool {
    search_key(&track.title) == search_key(title)
        && track.duration_ms.abs_diff(duration) <= 5000
        && artist.is_none_or(|name| {
            search_key(&track.artist.name) == search_key(name)
                || track.contributors.as_ref().is_some_and(|artists| {
                    artists
                        .iter()
                        .any(|a| search_key(&a.name) == search_key(name))
                })
        })
}

fn unambiguous(mut tracks: Vec<DiscoveryTrack>) -> Option<DiscoveryTrack> {
    let first = tracks.pop()?;
    tracks
        .iter()
        .all(|track| track.id == first.id && track.artist.id == first.artist.id)
        .then_some(first)
}

// A conservative recommendation-only fallback for legacy records with no
// published metadata. Require the exact title and a narrow duration window,
// and reject matches belonging to multiple artists.
async fn recover_cached(
    catalog: &Catalog,
    seed: &str,
    title: &str,
    duration: u64,
) -> Result<(), AuthFailure> {
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT DISTINCT a.id
         FROM recordings r JOIN recording_credits c ON c.recording_id=r.id AND c.role='credited'
         JOIN artists a ON a.id=c.artist_id
         JOIN discovery_artist_identities d ON d.artist_id=a.id
         JOIN metadata_evidence e ON e.entity_id=r.id AND e.kind='recording'
             AND e.origin='deezer' AND e.field='metadata'
         WHERE r.id<>? AND r.merged_to IS NULL AND r.sort_key=?
           AND abs(r.duration_ms-?)<=2000 AND json_type(e.value,'$.discovery_id')='text'
         ORDER BY a.id LIMIT 2",
    )
    .bind(seed)
    .bind(search_key(title))
    .bind(duration as i64)
    .fetch_all(&catalog.database)
    .await?;
    let [first] = rows.as_slice() else {
        // Do not keep a provisional match once conflicting evidence appears.
        sqlx::query("DELETE FROM recommendation_seed_artist_hints WHERE recording_id=?")
            .bind(seed)
            .execute(&catalog.database)
            .await?;
        eprintln!("Recommendation seed: missing or ambiguous catalog match for {seed}");
        return Ok(());
    };
    // Do not assign a Deezer recording identity based only on title and duration.
    // The provisional artist is superseded by verified or canonical credits.
    sqlx::query(
        "INSERT INTO recommendation_seed_artist_hints VALUES (?, ?)
         ON CONFLICT(recording_id) DO UPDATE SET artist_id=excluded.artist_id",
    )
    .bind(seed)
    .bind(first)
    .execute(&catalog.database)
    .await?;
    eprintln!("Recommendation seed: unambiguous cached artist recovered for {seed}");
    Ok(())
}

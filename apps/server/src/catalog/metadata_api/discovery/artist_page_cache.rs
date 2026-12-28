//! The terminal, reconciled artist view only. Provider evidence and personal
//! visibility decisions are maintained by their existing, separate paths.
use std::{future::Future, sync::LazyLock};

use meowwave_native_music::provider_registry::central::SourceOperation;
use sqlx::SqlitePool;
use tokio::sync::Semaphore;

use super::*;
use crate::{auth::now_ms, metadata::single_flight::SingleFlight};

const REFRESH_MS: i64 = 90 * 1000;
const RETRY_MS: i64 = 5 * 60 * 1000;
const MAX_PAYLOAD: usize = 1024 * 1024;
const MAX_ROWS: i64 = 128;
static FLIGHT: LazyLock<SingleFlight> = LazyLock::new(SingleFlight::default);
static BACKGROUND: Semaphore = Semaphore::const_new(4);

#[derive(Clone, Debug, Eq, PartialEq)]
struct Key {
    artist: String,
    context: String,
    direct_artwork: Option<bool>,
}

async fn key(catalog: &Catalog, id: &str) -> Result<Option<Key>, MetadataError> {
    let canonical = Uuid::parse_str(id).ok().map(|id| id.to_string());
    let id = canonical.as_deref().unwrap_or(id);
    let related = super::group_page::related_ids(catalog, id)
        .await
        .map_err(|_| MetadataError::Unavailable)?;
    let Some(policy) = crate::source_policy::server_rules(&catalog.database).await else {
        return Err(MetadataError::Unavailable);
    };
    let ai_revision = crate::ai::Settings::read(&catalog.database)
        .await
        .ok()
        .filter(|settings| settings.usable())
        .map(|settings| settings.version);
    let configured = (
        catalog.discovery.is_some(),
        catalog.bandcamp.is_some(),
        catalog.netease.is_some(),
        catalog.monochrome.is_some(),
        catalog.khinsider.is_some(),
    );
    if let Some((profile, mut keys)) = related {
        keys.sort();
        let (name, edits): (Option<String>, String) = sqlx::query_as(
            "SELECT (SELECT display_name FROM admin_artist_profiles WHERE artist_id=?1),
                    (SELECT json_group_array(json_array(first_release_id, second_release_id,
                                                        active, revision, retained_title))
                     FROM (SELECT * FROM artist_release_decisions
                           WHERE artist_id=?1 AND provenance='admin'
                           ORDER BY first_release_id, second_release_id))",
        )
        .bind(&profile.id)
        .fetch_one(&catalog.database)
        .await?;
        return Ok(Some(Key {
            artist: profile.id,
            direct_artwork: None,
            context: serde_json::to_string(&(
                policy,
                configured,
                keys,
                profile.name,
                name,
                edits,
                ai_revision,
                "ai-page-v8",
            ))
            .map_err(|_| MetadataError::Unavailable)?,
        }));
    }
    // A provider-only page may not yet have been linked. Cache it under the
    // exact provider ID, never under the name. Linking replaces this route's
    // key with the canonical UUID above.
    let Some(source) = crate::catalog::artist_identity_groups::artist_source(id) else {
        return Ok(None);
    };
    if !policy.allows(SourceOperation::Metadata, source) {
        return Ok(None);
    }
    let direct_artwork = Some(policy.allows(SourceOperation::Artwork, source));
    let context =
        serde_json::to_string(&(policy, configured)).map_err(|_| MetadataError::Unavailable)?;
    Ok(Some(Key {
        artist: id.to_owned(),
        context,
        direct_artwork,
    }))
}

// Exact provider adapters may retain a short, admitted in-memory result across
// a policy edit. Scope the persisted view even if the raw provider cache is warm.
fn strip_for_policy(key: &Key, result: &mut DiscoveryResult) {
    if key.direct_artwork != Some(false) {
        return;
    }
    fn album_artwork(album: &mut crate::metadata::deezer::DiscoveryAlbum) {
        album.artwork = None;
        if let Some(artist) = &mut album.artist {
            artist.artwork = None;
        }
    }
    for artist in &mut result.artists {
        artist.artwork = None;
    }
    for album in &mut result.albums {
        album_artwork(album);
    }
    for track in &mut result.tracks {
        track.artist.artwork = None;
        for artist in track.contributors.iter_mut().flatten() {
            artist.artwork = None;
        }
        if let Some(album) = &mut track.album {
            album_artwork(album);
        }
    }
}

async fn lookup(database: &SqlitePool, key: &Key) -> Option<(DiscoveryResult, i64)> {
    let (payload, refresh_at): (String, i64) = sqlx::query_as(
        "SELECT payload, refresh_at FROM artist_discography_snapshots
         WHERE artist_id=? AND context=?",
    )
    .bind(&key.artist)
    .bind(&key.context)
    .fetch_optional(database)
    .await
    .ok()??;
    Some((serde_json::from_str(&payload).ok()?, refresh_at))
}

/// Read only the exact card in the current policy-scoped snapshot. A thumbnail
/// request must never launch a discography refresh or import the album.
pub(in crate::catalog) async fn album_cover(
    catalog: &Catalog,
    artist: Uuid,
    album: &str,
) -> Result<Option<String>, MetadataError> {
    let Some(key) = key(catalog, &artist.to_string()).await? else {
        return Ok(None);
    };
    let Some((view, _)) = lookup(&catalog.database, &key).await else {
        return Ok(None);
    };
    Ok(view
        .albums
        .into_iter()
        .find(|row| row.id == album)
        .and_then(|row| row.artwork))
}

async fn persist(
    database: &SqlitePool,
    key: &Key,
    result: &DiscoveryResult,
    now: i64,
    replace_partial: bool,
) -> Result<(), MetadataError> {
    if result.next_offset.is_some()
        || result.artists.is_empty()
        || (result.albums.is_empty() && result.tracks.is_empty())
    {
        return Ok(());
    }
    let payload = serde_json::to_string(result).map_err(|_| MetadataError::Unavailable)?;
    if payload.len() > MAX_PAYLOAD {
        return Ok(());
    }
    let mut tx = database.begin().await?;
    sqlx::query(
        "INSERT INTO artist_discography_snapshots
         (artist_id, context, payload, observed_at, refresh_at) VALUES(?,?,?,?,?)
         ON CONFLICT(artist_id) DO UPDATE SET context=excluded.context, payload=excluded.payload,
         observed_at=excluded.observed_at, refresh_at=excluded.refresh_at
         WHERE artist_discography_snapshots.context<>excluded.context
               OR json_extract(excluded.payload, '$.partial')=0
               OR json_extract(artist_discography_snapshots.payload, '$.partial')=1
               OR ?=1",
    )
    .bind(&key.artist)
    .bind(&key.context)
    .bind(payload)
    .bind(now)
    .bind(now + if result.partial { RETRY_MS } else { REFRESH_MS })
    .bind(replace_partial)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "DELETE FROM artist_discography_snapshots WHERE artist_id IN (
            SELECT artist_id FROM artist_discography_snapshots
            ORDER BY observed_at DESC, artist_id LIMIT -1 OFFSET ?)",
    )
    .bind(MAX_ROWS)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

async fn revalidate<F>(
    database: &SqlitePool,
    key: &Key,
    refresh: F,
) -> Result<DiscoveryResult, MetadataError>
where
    F: Future<Output = Result<(DiscoveryResult, bool), MetadataError>>,
{
    let (result, cacheable) = refresh.await?;
    if let Some(now) = now_ms().filter(|_| cacheable) {
        // Caching must never make provider data unavailable for a cold load.
        if let Err(error) = persist(database, key, &result, now, false).await {
            if crate::metadata::debug_enabled() {
                eprintln!("Artist discography snapshot was not saved: {error}");
            }
        }
    }
    Ok(result)
}

async fn load<F>(
    database: SqlitePool,
    key: Key,
    refresh: F,
) -> Result<DiscoveryResult, MetadataError>
where
    F: Future<Output = Result<(DiscoveryResult, bool), MetadataError>> + Send + 'static,
{
    if let Some((saved, next)) = lookup(&database, &key).await {
        if crate::metadata::debug_enabled() {
            eprintln!(
                "ai artist-page: snapshot hit albums={} refresh_due={}",
                saved.albums.len(),
                now_ms().is_some_and(|now| now >= next)
            );
        }
        if now_ms().is_some_and(|now| now >= next) {
            if let Ok(slot) = BACKGROUND.try_acquire() {
                if let Some(guard) = FLIGHT.try_enter(&key.artist) {
                    tokio::spawn(async move {
                        let (_slot, _guard) = (slot, guard);
                        let Some(now) = now_ms() else { return };
                        // Lease and retry delay are persisted even if the
                        // refresh is partial or the server is restarted.
                        let attempt = sqlx::query(
                            "UPDATE artist_discography_snapshots SET refresh_at=?
                             WHERE artist_id=? AND context=? AND refresh_at<=?",
                        )
                        .bind(now + RETRY_MS)
                        .bind(&key.artist)
                        .bind(&key.context)
                        .bind(now)
                        .execute(&database)
                        .await;
                        if attempt.is_ok_and(|result| result.rows_affected() > 0) {
                            let _ = revalidate(&database, &key, refresh).await;
                        }
                    });
                }
            }
        }
        return Ok(saved);
    }
    let _guard = FLIGHT.enter(&key.artist).await?;
    if let Some((saved, _)) = lookup(&database, &key).await {
        return Ok(saved);
    }
    revalidate(&database, &key, refresh).await
}

// A forced run can be partial because other candidates were unavailable, even
// when it still contains every previously visible release and popular track.
// Publish confirmed alias changes in that case, without discarding old coverage.
fn covers_previous(current: &DiscoveryResult, previous: &DiscoveryResult) -> bool {
    let representative = |id: &str| {
        current
            .release_card_aliases
            .get(id)
            .cloned()
            .unwrap_or_else(|| id.into())
    };
    let visible: std::collections::HashSet<_> = current
        .albums
        .iter()
        .map(|album| album.id.as_str())
        .collect();
    previous
        .albums
        .iter()
        .all(|album| visible.contains(representative(&album.id).as_str()))
        && previous.tracks.iter().all(|track| {
            current.tracks.iter().any(|other| {
                other.id == track.id
                    || (track
                        .album
                        .as_ref()
                        .zip(other.album.as_ref())
                        .is_some_and(|(a, b)| representative(&a.id) == representative(&b.id))
                        && track.title == other.title
                        && track.duration_ms.abs_diff(other.duration_ms) <= 2500
                        && track.artist.name == other.artist.name)
            })
        })
}

/// Reuse import's exhaustive release review and publish its result to the
/// same artist snapshot that ordinary page reads consume. The normal cache
/// cannot short-circuit this explicit action.
pub(super) async fn force_import_page(
    catalog: &Catalog,
    id: &str,
) -> Result<DiscoveryResult, MetadataError> {
    let expected = key(catalog, id).await?;
    let _guard = FLIGHT.enter(id).await?;
    let mut result = Box::pin(super::import_artist::page(catalog, id, None)).await?;
    if let Some(current) = key(catalog, id).await? {
        if Some(&current) == expected.as_ref() {
            strip_for_policy(&current, &mut result);
            if let Some(now) = now_ms() {
                // Publish a complete result immediately. Retain the last
                // complete snapshot when a provider returns partial data
                // that would discard earlier coverage.
                if !result.artists.is_empty()
                    && (!result.albums.is_empty() || !result.tracks.is_empty())
                {
                    let replace_partial = result.partial
                        && lookup(&catalog.database, &current)
                            .await
                            .is_some_and(|(previous, _)| covers_previous(&result, &previous));
                    persist(&catalog.database, &current, &result, now, replace_partial).await?;
                }
            }
        } else {
            result.partial = true;
        }
    }
    Ok(result)
}

pub(in crate::catalog) async fn resolve(
    catalog: Arc<Catalog>,
    mut query: DiscoveryQuery,
) -> Result<DiscoveryResult, MetadataError> {
    let Some(requested) = query
        .id
        .as_deref()
        .filter(|_| matches!(query.scope, Scope::Artist) && query.q.is_none() && query.offset == 0)
    else {
        let result = super::resolve(&catalog, query).await?;
        return present(&catalog.database, result).await;
    };
    let requested = requested.to_owned();
    let Some(cache_key) = key(&catalog, &requested).await? else {
        let result = super::resolve(&catalog, query).await?;
        return present(&catalog.database, result).await;
    };
    let original = query.clone();
    query.id = Some(cache_key.artist.clone());
    let database = catalog.database.clone();
    let presentation_database = database.clone();
    let expected = cache_key.clone();
    let canonical = cache_key.artist.clone();
    let route = requested.clone();
    let mut result = load(database, cache_key, async move {
        let mut result = super::resolve(&catalog, query).await?;
        let after = key(&catalog, &route).await?;
        if after.as_ref() == Some(&expected) {
            strip_for_policy(&expected, &mut result);
            return Ok((result, true));
        }
        // A valid provider-only route can become a canonical artist while it
        // is being read (e.g. another user's search proves identity). Replay
        // once against the current route/policy, never caching under stale scope.
        let mut current = super::resolve(&catalog, original).await?;
        if key(&catalog, &route).await? != after {
            return Err(MetadataError::Unavailable);
        }
        if let Some(key) = after.as_ref() {
            strip_for_policy(key, &mut current);
        }
        Ok((current, false))
    })
    .await?;
    if requested != canonical && result.artists.iter().any(|artist| artist.id == canonical) {
        result.canonical_artists.insert(requested, canonical);
    }
    // A force/import page can be stored with raw provider credit names.
    // Apply the canonical display spelling when presenting that snapshot.
    present(&presentation_database, result).await
}

async fn present(
    database: &SqlitePool,
    mut result: DiscoveryResult,
) -> Result<DiscoveryResult, MetadataError> {
    super::artist_groups::display_names::apply(database, &mut result)
        .await
        .map_err(|_| MetadataError::Unavailable)?;
    Ok(result)
}

#[cfg(test)]
mod tests;

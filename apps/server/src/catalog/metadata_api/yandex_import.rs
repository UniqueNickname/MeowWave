//! Authenticated, resumable, metadata-only artist indexing for supported automatic imports.
use super::import_lookup::no_store;
use super::*;
use crate::metadata::deezer::{DiscoveryQuery, Scope};
use axum::extract::rejection::JsonRejection;
use meowwave_native_music::{discovery_id::ScopedProvider, provider_registry::central::SourceId};
use serde::Serialize;
use std::{
    collections::{BTreeMap, HashSet},
    sync::OnceLock,
};
use tokio::time::timeout;

mod cache;
mod choice;
use choice::{TrackChoice, TrackInput};
use discovery::import_artist::name_key;

static FLIGHT: OnceLock<crate::metadata::single_flight::SingleFlight> = OnceLock::new();

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Input {
    #[serde(rename = "job_id")]
    _job_id: Uuid,
    preview_id: Uuid,
    artist: String,
    track: Option<TrackInput>,
}

fn source(entity: DiscoveryEntity, id: &str) -> Option<SourceId> {
    match entity.scoped(id) {
        Some(ScopedProvider::Bandcamp) => Some(SourceId::Bandcamp),
        Some(ScopedProvider::Netease) => Some(SourceId::Netease),
        Some(ScopedProvider::Monochrome) => Some(SourceId::Monochrome),
        Some(ScopedProvider::Khinsider) => Some(SourceId::Khinsider),
        None => entity.valid(id).then_some(SourceId::Deezer),
    }
}
fn album_source(id: &str) -> Option<SourceId> {
    source(DiscoveryEntity::Album, id)
}
fn track_source(id: &str) -> Option<SourceId> {
    source(DiscoveryEntity::Track, id)
}

fn valid_label(value: &str, limit: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= limit
        && !value.chars().any(char::is_control)
}

async fn policy(catalog: &Catalog) -> Result<(Vec<SourceId>, String), AuthFailure> {
    let order = import_lookup::plan(catalog).await?;
    let settings = crate::ai::Settings::read(&catalog.database).await?;
    let signature = serde_json::to_string(&(&order, settings.version, settings.enabled))
        .map_err(|_| AuthFailure::Unavailable)?;
    Ok((order, signature))
}

async fn preview_owner(
    catalog: &Catalog,
    user: &str,
    input: &Input,
) -> Result<(String, bool), AuthFailure> {
    let title = input.track.as_ref().map(|track| track.title.as_str());
    // Spotify's account-library JSON carries only artistName rather than
    // the full credits. Derive permission to use incomplete credits from the
    // stored source row, not a new claim in the analysis request.
    let source: Option<(String, bool)> = sqlx::query_as(
        "SELECT p.source, max(CASE WHEN p.source='json' AND json_array_length(i.payload,'$.artists')=1
          AND length(i.provider_ref)=36 AND i.provider_ref LIKE 'spotify:track:%'
          THEN 1 ELSE 0 END) FROM import_previews p
         JOIN import_preview_items i ON i.preview_id=p.id
         WHERE p.id=?1 AND p.user_id=?2 AND p.source IN ('yandex','csv','json','m3u','m3u8','local_files') AND p.state IN ('open','applied')
           AND EXISTS(SELECT 1 FROM json_each(i.payload,'$.artists') WHERE value=?3)
           AND (?4 IS NULL OR json_extract(i.payload,'$.title')=?4) GROUP BY p.source LIMIT 1",
    )
    .bind(input.preview_id.to_string())
    .bind(user)
    .bind(&input.artist)
    .bind(title)
    .fetch_optional(&catalog.database)
    .await?;
    source.ok_or(AuthFailure::ImportPreviewNotFound)
}

pub(super) async fn analyze(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !valid_label(&input.artist, 128)
        || input.track.as_ref().is_some_and(|track| {
            !valid_label(&track.title, 300)
                || track.artists.is_empty()
                || track.artists.len() > 20
                || !track.artists.iter().all(|artist| valid_label(artist, 128))
                || track
                    .album
                    .as_ref()
                    .is_some_and(|album| !valid_label(album, 300))
                || track
                    .duration_ms
                    .is_some_and(|ms| ms == 0 || ms > 86_400_000)
        })
    {
        return Err(AuthFailure::Validation);
    }
    let user = authenticate(&catalog, peer, &headers).await?;
    let (preview_source, primary_only) = preview_owner(&catalog, &user, &input).await?;
    let requested = name_key(&input.artist);
    // Different imports may encounter aliases of the same artist concurrently.
    let lock = format!("yandex/{user}");
    let _flight = FLIGHT
        .get_or_init(Default::default)
        .enter(&lock)
        .await
        .map_err(failure)?;
    let (order, signature) = policy(&catalog).await?;
    let saved = cache::load(&catalog.database, &user, &requested, &signature).await?;
    if let Some(track) = input.track {
        // A changed source policy never permits publishing stale choices.
        let Some((_, index, _)) = saved.filter(|(_, index, due)| index.done() && !due) else {
            return Ok(no_store(serde_json::json!({"needs_analysis":true})));
        };
        let file_edition = preview_source == "local_files";
        let unindexed = if !file_edition && track.artists.len() > 1 {
            cache::unindexed_credits(&catalog.database, &user, &signature, &track.artists).await?
        } else {
            HashSet::new()
        };
        let chosen = choice::select(
            &catalog,
            &track,
            &index,
            &order,
            file_edition,
            &unindexed,
            primary_only,
        )
        .await;
        if policy(&catalog).await?.1 != signature {
            return Ok(no_store(serde_json::json!({"needs_analysis":true})));
        }
        return Ok(no_store(
            serde_json::json!({"choice":chosen, "partial":index.partial}),
        ));
    }
    if let Some((_, index, _)) = saved
        .as_ref()
        .filter(|(_, index, due)| index.done() && !due)
    {
        // Reading a completed analysis must not extend its 24-hour lifetime.
        return Ok(no_store(progress(index)));
    }
    let (key, mut index) = match saved {
        Some((key, index, false)) => (key, index),
        previous => {
            let (groups, partial) =
                match discovery::import_artist::find(&catalog, &input.artist).await {
                    Ok(found) => found,
                    Err(_) => (vec![], true),
                };
            if let Some((key, index, _)) = previous {
                (key, index.renew(groups, partial))
            } else {
                (
                    requested.clone(),
                    cache::Index::new(requested, groups, partial),
                )
            }
        }
    };
    // Each request performs one artist-group review or a bounded number of
    // release lookups, then persists a checkpoint. A resumed job continues
    // rather than scanning the whole artist again.
    if index.next_group < index.groups.len() {
        let group = index.groups[index.next_group].clone();
        let previous = index.previous_fingerprints(&group.id);
        match Box::pin(discovery::import_artist::page(
            &catalog,
            &group.id,
            previous.as_ref(),
        ))
        .await
        {
            Ok(page) => index.add_page(&group.id, page, &order),
            Err(_) => index.partial = true,
        }
        index.next_group += 1;
        index.finish_listing();
    } else {
        index.finish_listing();
        for _ in 0..4 {
            let Some(release) = index.albums.get(index.next_album).cloned() else {
                break;
            };
            if album_source(&release.id).is_some_and(|source| order.contains(&source)) {
                let query = DiscoveryQuery {
                    scope: Scope::Release,
                    id: Some(release.id.clone()),
                    q: None,
                    offset: 0,
                };
                let mut page = timeout(
                    Duration::from_secs(15),
                    discovery::resolve(&catalog, query.clone()),
                )
                .await;
                if !matches!(&page, Ok(Ok(result)) if !result.partial) {
                    if let Ok(Ok(retry)) =
                        timeout(Duration::from_secs(15), discovery::resolve(&catalog, query)).await
                    {
                        if !retry.partial || !matches!(&page, Ok(Ok(_))) {
                            page = Ok(Ok(retry));
                        }
                    }
                }
                match page {
                    Ok(Ok(page)) => {
                        index.store_release(
                            &release,
                            page.tracks
                                .into_iter()
                                .filter_map(|track| {
                                    TrackChoice::from_track(track, &release.root, Some(&release))
                                })
                                .collect(),
                            page.partial,
                        );
                    }
                    _ => index.partial = true,
                }
            } else {
                index.partial = true;
            }
            index.next_album += 1;
        }
    }
    if policy(&catalog).await?.1 != signature {
        return Ok(no_store(serde_json::json!({"needs_analysis":true})));
    }
    cache::save(&catalog.database, &user, &key, &signature, &index).await?;
    Ok(no_store(progress(&index)))
}

fn progress(index: &cache::Index) -> serde_json::Value {
    serde_json::json!({
        "done":index.done(),"partial":index.partial,
        "artists_checked":index.next_group,"artists_total":index.groups.len(),
        "releases_checked":index.next_album,"releases_total":index.albums.len()
    })
}

#[cfg(test)]
mod tests;

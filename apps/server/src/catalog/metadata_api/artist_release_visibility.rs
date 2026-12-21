//! Account-local, reversible discography preferences. No catalog or audio mutation.
use std::collections::BTreeMap;

use axum::extract::rejection::JsonRejection;
use serde::Serialize;
use sqlx::SqliteConnection;

use super::{release_decisions as store, *};
use crate::{catalog::artist_identity_groups as groups, metadata::deezer::DiscoveryAlbum};

const ARTIST_LIMIT: usize = 128;
const USER_LIMIT: i64 = 4096;
const CARD_LIMIT: usize = 2048;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    hidden: bool,
}

#[derive(sqlx::FromRow, Serialize)]
struct HiddenRelease {
    release_id: String,
    title: String,
    release_type: Option<String>,
    release_date: Option<String>,
}

#[derive(Serialize)]
struct Visibility {
    hidden_releases: Vec<HiddenRelease>,
    release_visibility_ids: BTreeMap<String, String>,
}

fn descriptor(album: DiscoveryAlbum) -> Option<HiddenRelease> {
    fn safe(value: &str, max: usize) -> bool {
        !value.trim().is_empty() && value.len() <= max && !value.chars().any(char::is_control)
    }
    safe(&album.title, 1024).then(|| HiddenRelease {
        release_id: album.id,
        title: album.title,
        release_type: album.release_type.filter(|value| safe(value, 32)),
        release_date: album.release_date.filter(|value| safe(value, 16)),
    })
}

async fn evidence(
    db: &mut SqliteConnection,
    artist: &str,
) -> Result<BTreeMap<String, HiddenRelease>, AuthFailure> {
    let mut items = BTreeMap::new();
    let keys = groups::keys_for(db, artist).await?;
    for key in &keys {
        let Some(source) = groups::artist_source(key) else {
            continue;
        };
        let raw: Option<String> = sqlx::query_scalar(
            "SELECT payload FROM artist_identity_page_snapshots WHERE discovery_id=?",
        )
        .bind(key)
        .fetch_optional(&mut *db)
        .await?;
        let Some(page): Option<DiscoveryResult> =
            raw.as_deref().and_then(|s| serde_json::from_str(s).ok())
        else {
            continue;
        };
        for album in page.albums {
            if items.len() >= CARD_LIMIT {
                break;
            }
            if store::album_source(&album.id) == Some(source)
                && album.artist.as_ref().is_some_and(|a| a.id == *key)
            {
                if let Some(item) = descriptor(album) {
                    items.insert(item.release_id.clone(), item);
                }
            }
        }
        for track in page.tracks {
            if items.len() >= CARD_LIMIT {
                break;
            }
            let Some(album) = track.album else {
                continue;
            };
            let primary = album.artist.as_ref().map(|artist| &artist.id);
            // Match the guest-card rule by exact credit, not by the name in a
            // provider's related albums. All IDs must also be valid for this
            // provider; a track nested in another provider cannot grant edits.
            if store::album_source(&album.id) == Some(source)
                && DiscoveryEntity::Track.valid(&track.id)
                && DiscoveryEntity::Track.scoped(&track.id)
                    == DiscoveryEntity::Album.scoped(&album.id)
                && primary.is_some_and(|id| {
                    groups::artist_source(id) == Some(source) && !keys.contains(id)
                })
                && std::iter::once(&track.artist)
                    .chain(track.contributors.iter().flatten())
                    .any(|credit| {
                        groups::artist_source(&credit.id) == Some(source)
                            && keys.contains(&credit.id)
                    })
            {
                if let Some(item) = descriptor(album) {
                    items.entry(item.release_id.clone()).or_insert(item);
                }
            }
        }
    }
    Ok(items)
}

fn groups_for(
    raw: impl IntoIterator<Item = String>,
    edges: Vec<store::Pair>,
) -> BTreeMap<String, String> {
    let mut mapping: BTreeMap<_, _> = raw.into_iter().map(|id| (id.clone(), id)).collect();
    for (left, right) in edges {
        let a = mapping.get(&left).unwrap_or(&left).clone();
        let b = mapping.get(&right).unwrap_or(&right).clone();
        let first = a.as_str().min(&b).to_owned();
        let second = a.as_str().max(&b);
        for id in mapping.values_mut().filter(|id| id.as_str() == second) {
            *id = first.clone();
        }
        mapping.insert(left, first.clone());
        mapping.insert(right, first);
    }
    mapping
}

async fn hidden(
    db: &mut SqliteConnection,
    user: &str,
    artist: &str,
) -> Result<Vec<HiddenRelease>, AuthFailure> {
    Ok(sqlx::query_as(
        "SELECT release_id, title, release_type, release_date
         FROM hidden_artist_releases WHERE user_id=? AND artist_id=? ORDER BY title, release_id LIMIT ?",
    )
    .bind(user)
    .bind(artist)
    .bind(ARTIST_LIMIT as i64)
    .fetch_all(db)
    .await?)
}

fn group<'a>(mapping: &'a BTreeMap<String, String>, id: &'a str) -> &'a str {
    mapping.get(id).map_or(id, String::as_str)
}

async fn apply(
    db: &mut SqliteConnection,
    user: &str,
    artist: &str,
    id: &str,
    next: bool,
    items: &BTreeMap<String, HiddenRelease>,
    result: &Visibility,
) -> Result<(), AuthFailure> {
    let map = &result.release_visibility_ids;
    let peers = result
        .hidden_releases
        .iter()
        .filter(|old| group(map, &old.release_id) == group(map, id));
    if !next {
        for old in peers {
            sqlx::query("DELETE FROM hidden_artist_releases WHERE user_id=? AND artist_id=? AND release_id=?")
                .bind(user)
                .bind(artist)
                .bind(&old.release_id)
                .execute(&mut *db)
                .await?;
        }
        return Ok(());
    }
    let mut peers = peers;
    if peers.next().is_some() {
        return Ok(());
    }
    let picked = items
        .get(id)
        .or_else(|| {
            items
                .values()
                .find(|item| group(map, &item.release_id) == id)
        })
        .ok_or(AuthFailure::ReleaseNotFound)?;
    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM hidden_artist_releases WHERE user_id=?")
            .bind(user)
            .fetch_one(&mut *db)
            .await?;
    if count >= USER_LIMIT || result.hidden_releases.len() >= ARTIST_LIMIT {
        return Err(AuthFailure::Conflict);
    }
    sqlx::query("INSERT INTO hidden_artist_releases (user_id,artist_id,release_id,title,release_type,release_date)
                 VALUES(?,?,?,?,?,?)")
        .bind(user)
        .bind(artist)
        .bind(&picked.release_id)
        .bind(&picked.title)
        .bind(&picked.release_type)
        .bind(&picked.release_date)
        .execute(db)
        .await?;
    Ok(())
}

fn private(result: Visibility) -> Response {
    ([(header::CACHE_CONTROL, "private, no-store")], Json(result)).into_response()
}

pub(super) async fn read(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(artist) = path.map_err(|_| AuthFailure::Validation)?;
    let mut tx = catalog.database.begin().await?;
    let user = require_active(&mut *tx, &headers).await?.user_id;
    let result = visibility(&mut tx, &user, &artist.to_string(), None).await?;
    tx.commit().await?;
    Ok(private(result))
}

pub(super) async fn write(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<(Uuid, String)>, PathRejection>,
    body: Result<Json<Change>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path((artist, id)) = path.map_err(|_| AuthFailure::Validation)?;
    let Json(change) = body.map_err(|_| AuthFailure::Validation)?;
    if artist.is_nil() || store::album_source(&id).is_none() {
        return Err(AuthFailure::Validation);
    }
    let mut tx = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let user = require_active(&mut *tx, &headers).await?.user_id;
    let result = visibility(
        &mut tx,
        &user,
        &artist.to_string(),
        Some((&id, change.hidden)),
    )
    .await?;
    tx.commit().await?;
    Ok(private(result))
}

async fn visibility(
    db: &mut SqliteConnection,
    user: &str,
    artist: &str,
    change: Option<(&str, bool)>,
) -> Result<Visibility, AuthFailure> {
    let items = evidence(db, artist).await?;
    let decisions = store::decisions(db, artist).await?;
    let edges = store::projection(store::legacy(db, artist).await?, &decisions);
    let mut result = Visibility {
        hidden_releases: hidden(db, user, artist).await?,
        release_visibility_ids: groups_for(items.keys().cloned(), edges),
    };
    if let Some((id, next)) = change {
        apply(db, user, artist, id, next, &items, &result).await?;
        result.hidden_releases = hidden(db, user, artist).await?;
    }
    Ok(result)
}

#[cfg(test)]
mod tests;

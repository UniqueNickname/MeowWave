//! Read-only, generation-scoped views over the optional immutable catalog.
use axum::extract::{rejection::PathRejection, Path};

use super::*;
use crate::catalog::{local_identity::valid_external_id, proposals::valid_label};
use std::collections::HashSet;

#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "snake_case")]
enum EntityKind {
    Artist,
    Release,
    Recording,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::catalog) struct EntityQuery {
    limit: Option<u16>,
    cursor: Option<String>,
}

#[derive(sqlx::FromRow)]
struct Member {
    id: i64,
    external_id: String,
    title: String,
    artist: Option<String>,
    artist_ref: Option<String>,
    album: Option<String>,
    album_ref: Option<String>,
    duration_ms: Option<i64>,
    year: Option<i32>,
    album_year: Option<i32>,
}

impl Member {
    fn album_card(&self) -> Option<local::SeedHit> {
        valid_hit(local::SeedHit {
            entity: "release".into(),
            external_id: self.album_ref.clone()?,
            title: self.album.clone()?,
            artist: None,
            album: None,
            duration_ms: None,
            artist_ref: None,
            album_ref: None,
            year: self.album_year,
        })
    }

    fn hit(self) -> Option<local::SeedHit> {
        valid_hit(local::SeedHit {
            entity: "recording".into(),
            external_id: self.external_id,
            title: self.title,
            artist: self.artist,
            album: self.album,
            duration_ms: self.duration_ms,
            artist_ref: self.artist_ref,
            album_ref: self.album_ref,
            year: self.year,
        })
    }
}

fn valid_hit(mut hit: local::SeedHit) -> Option<local::SeedHit> {
    if !valid_external_id(&hit.external_id) || !valid_label(&hit.title, 300) {
        return None;
    }
    hit.artist = hit.artist.filter(|value| valid_label(value, 300));
    hit.album = hit.album.filter(|value| valid_label(value, 300));
    hit.artist_ref = hit.artist_ref.filter(|value| valid_external_id(value));
    hit.album_ref = hit.album_ref.filter(|value| valid_external_id(value));
    hit.duration_ms = hit.duration_ms.filter(|value| *value > 0);
    hit.year = hit.year.filter(|value| (1..=9999).contains(value));
    Some(hit)
}

pub(in crate::catalog) async fn read(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<(String, String)>, PathRejection>,
    query: Result<Query<EntityQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path((kind, id)) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let kind = match kind.as_str() {
        "artist" => EntityKind::Artist,
        "release" => EntityKind::Release,
        "recording" => EntityKind::Recording,
        _ => return Err(AuthFailure::Validation),
    };
    let limit = query.limit.unwrap_or(50);
    if !(1..=64).contains(&limit) || !valid_external_id(&id) {
        return Err(AuthFailure::Validation);
    }
    let user = {
        let mut db = catalog.database.acquire().await?;
        require_active(&mut *db, &headers).await?.user_id
    };
    let _permit = catalog.local_identity.search_permit()?;
    let mut snapshot = catalog
        .local_identity
        .open_snapshot_for_search()
        .await
        .ok_or(AuthFailure::Unavailable)?;
    let context =
        serde_json::json!(["catalog-entity/v1", user, snapshot.id, kind.name(), id]).to_string();
    let after: Option<i64> = query
        .cursor
        .map(|cursor| {
            if cursor.len() > 4096 || matches!(kind, EntityKind::Recording) {
                return Err(AuthFailure::Validation);
            }
            let bytes = URL_SAFE_NO_PAD
                .decode(cursor)
                .map_err(|_| AuthFailure::Validation)?;
            let value = open_sealed(&catalog.cursor_cipher, &bytes, context.as_bytes())
                .map_err(|_| AuthFailure::CursorExpired)?;
            serde_json::from_value(value).map_err(|_| AuthFailure::Validation)
        })
        .transpose()?;
    let (entity, mut rows) = read_page(&mut snapshot.db, kind, &id, after, limit).await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?.id;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &catalog.cursor_cipher,
            &serde_json::json!(last),
            context.as_bytes(),
        )?))
    } else {
        None
    };
    let mut items = Vec::new();
    if matches!(kind, EntityKind::Artist) {
        let mut seen_albums = HashSet::new();
        items.extend(
            rows.iter()
                .filter_map(Member::album_card)
                .filter(|entry| seen_albums.insert(entry.external_id.clone()))
                .map(|entry| SearchItem::CatalogOnly { entry }),
        );
    }
    let members: Vec<_> = rows.into_iter().filter_map(Member::hit).collect();
    let mut db = catalog.database.begin().await?;
    let links = local::linked_hits(&mut db, &members).await?;
    let mut seen = HashSet::new();
    let hits: Vec<_> = members
        .iter()
        .filter_map(|hit| {
            links
                .get(&(hit.entity.clone(), hit.external_id.clone()))
                .cloned()
        })
        .filter(|hit| seen.insert(hit.entity_id.clone()))
        .collect();
    let loaded = load_items(&mut db, &hits).await?;
    db.commit().await?;
    let mut canonical: HashMap<_, _> = hits
        .into_iter()
        .zip(loaded)
        .map(|(hit, item)| (hit.entity_id, item))
        .collect();
    for entry in members {
        if let Some(hit) = links.get(&(entry.entity.clone(), entry.external_id.clone())) {
            if let Some(item) = canonical.remove(&hit.entity_id) {
                items.push(item);
            }
        } else {
            items.push(SearchItem::CatalogOnly { entry });
        }
    }
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(SearchPage {
            items,
            has_more,
            next_cursor,
            snapshot_status: Some("ready"),
            catalog_entity: Some(entity),
        }),
    )
        .into_response())
}

impl EntityKind {
    fn name(self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Release => "release",
            Self::Recording => "recording",
        }
    }
}

macro_rules! members {
    ($condition:literal) => {
        concat!(
            "SELECT t.id,t.external_id,t.title,t.artist_display AS artist,a.external_id AS artist_ref,
                    t.album_display AS album,l.external_id AS album_ref,t.duration_ms,t.release_year AS year,l.release_year AS album_year
             FROM track t LEFT JOIN artist a ON a.id=t.artist_id
             LEFT JOIN album l ON l.id=t.album_id WHERE ",
            $condition
        )
    };
}

async fn read_page(
    db: &mut SqliteConnection,
    kind: EntityKind,
    id: &str,
    after: Option<i64>,
    limit: u16,
) -> Result<(local::SeedHit, Vec<Member>), AuthFailure> {
    if matches!(kind, EntityKind::Recording) {
        let sql = members!("t.external_id=?");
        let row = sqlx::query_as::<_, Member>(sql)
            .bind(id)
            .fetch_optional(db)
            .await?
            .ok_or(AuthFailure::TrackNotFound)?;
        // The recording header and playback row use the same typed ref and unknown values.
        let entity = local::SeedHit {
            entity: "recording".into(),
            external_id: row.external_id.clone(),
            title: row.title.clone(),
            artist: row.artist.clone(),
            album: row.album.clone(),
            duration_ms: row.duration_ms,
            artist_ref: row.artist_ref.clone(),
            album_ref: row.album_ref.clone(),
            year: row.year,
        };
        return Ok((
            valid_hit(entity).ok_or(AuthFailure::TrackNotFound)?,
            vec![row],
        ));
    }
    let (header_sql, member_sql, missing) = match kind {
        EntityKind::Artist => (
            "SELECT id,title,NULL FROM artist WHERE external_id=?",
            members!("t.artist_id=? AND t.id>? ORDER BY t.id LIMIT ?"),
            AuthFailure::ArtistNotFound,
        ),
        EntityKind::Release => (
            "SELECT id,title,release_year FROM album WHERE external_id=?",
            members!("t.album_id=? AND t.id>? ORDER BY t.id LIMIT ?"),
            AuthFailure::ReleaseNotFound,
        ),
        EntityKind::Recording => unreachable!(),
    };
    let (key, title, year): (i64, Option<String>, Option<i32>) = sqlx::query_as(header_sql)
        .bind(id)
        .fetch_optional(&mut *db)
        .await?
        .ok_or(missing)?;
    let entity = valid_hit(local::SeedHit {
        entity: kind.name().into(),
        external_id: id.into(),
        title: title.unwrap_or_default(),
        artist: None,
        album: None,
        duration_ms: None,
        artist_ref: None,
        album_ref: None,
        year,
    })
    .ok_or(AuthFailure::Unavailable)?;
    let rows = sqlx::query_as::<_, Member>(member_sql)
        .bind(key)
        .bind(after.unwrap_or(0))
        .bind(i64::from(limit) + 1)
        .fetch_all(db)
        .await?;
    Ok((entity, rows))
}

#[cfg(test)]
mod tests;

use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::QueryBuilder;
use uuid::Uuid;

use crate::auth::{local_peer, open_sealed, require_active, seal, AuthFailure};

use super::{Artist, Catalog, RecordingRow, Track, TrackPage, SELECT_PLACED_TRACK};

pub(super) const SELECT_RELEASE: &str = "
    SELECT r.id, r.group_id, r.title, r.release_date, r.date_precision, r.cover_ref, g.type,
           (SELECT d.discovery_id FROM discovery_album_identities d WHERE d.release_id=r.id) AS discovery_id,
           (SELECT d.artwork FROM discovery_album_identities d WHERE d.release_id=r.id) AS discovery_artwork,
           (
               SELECT json_group_array(json_object(
                   'id', a.id,
                   'name', (SELECT name FROM canonical_artist_display_names WHERE id=a.id),
                   'country', a.country,
                   'discovery_id', (SELECT d.discovery_id FROM discovery_artist_identities d WHERE d.artist_id=a.id),
                   'artwork', (SELECT d.artwork FROM discovery_artist_identities d WHERE d.artist_id=a.id),
                   'alias_names', json((
                       SELECT json_group_array(n.value ORDER BY n.search_key, n.id)
                       FROM names n WHERE n.kind = 'artist' AND n.entity_id = a.id
                   ))
               ) ORDER BY a.first_position)
               FROM (
                   SELECT artist.id, artist.name, artist.country, min(c.position) AS first_position
                   FROM release_credits c
                   LEFT JOIN artist_identity_members identity ON identity.member_id=c.artist_id
                   JOIN artists artist ON artist.id=coalesce(identity.canonical_id,c.artist_id)
                   WHERE c.release_id = r.id
                   GROUP BY artist.id, artist.name, artist.country
                   UNION ALL
                   SELECT artist.id, artist.name, artist.country,
                          min(rt.disc * 1000000 + rt.position * 1000 + c.position) AS first_position
                   FROM release_tracks rt
                   JOIN recording_credits c ON c.recording_id = rt.recording_id
                   LEFT JOIN artist_identity_members identity ON identity.member_id=c.artist_id
                   JOIN artists artist ON artist.id=coalesce(identity.canonical_id,c.artist_id)
                   WHERE rt.release_id = r.id
                   AND NOT EXISTS (SELECT 1 FROM release_credits rc WHERE rc.release_id = r.id)
                   GROUP BY artist.id, artist.name, artist.country
               ) a
           ) AS artists
    FROM releases r
    JOIN release_groups g ON g.id = r.group_id";

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PageQuery {
    pub(super) cursor: Option<String>,
    limit: Option<u16>,
}

pub(super) fn page_limit(query: &PageQuery) -> Result<u16, AuthFailure> {
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    Ok(limit)
}

pub(super) fn decode_cursor(
    catalog: &Catalog,
    cursor: Option<String>,
    context: &str,
) -> Result<Option<serde_json::Value>, AuthFailure> {
    let Some(cursor) = cursor else {
        return Ok(None);
    };
    if cursor.len() > 4096 {
        return Err(AuthFailure::Validation);
    }
    let sealed = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| AuthFailure::Validation)?;
    open_sealed(&catalog.cursor_cipher, &sealed, context.as_bytes())
        .map(Some)
        .map_err(|_| AuthFailure::Validation)
}

pub(super) fn encode_cursor(
    catalog: &Catalog,
    value: serde_json::Value,
    context: &str,
) -> Result<String, AuthFailure> {
    Ok(URL_SAFE_NO_PAD.encode(seal(&catalog.cursor_cipher, &value, context.as_bytes())?))
}

#[derive(sqlx::FromRow)]
pub(super) struct ReleaseRow {
    id: String,
    group_id: String,
    title: String,
    release_date: Option<String>,
    date_precision: String,
    cover_ref: Option<String>,
    r#type: String,
    artists: String,
    discovery_id: Option<String>,
    discovery_artwork: Option<String>,
}

#[derive(Serialize)]
pub(super) struct Release {
    pub(super) id: Uuid,
    group_id: Uuid,
    title: String,
    artists: Vec<Artist>,
    #[serde(rename = "type")]
    kind: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    release_date: Option<String>,
    date_precision: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    cover_ref: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_artwork: Option<String>,
}

impl TryFrom<ReleaseRow> for Release {
    type Error = AuthFailure;

    fn try_from(row: ReleaseRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: Uuid::parse_str(&row.id).map_err(|_| AuthFailure::Unavailable)?,
            group_id: Uuid::parse_str(&row.group_id).map_err(|_| AuthFailure::Unavailable)?,
            title: row.title,
            artists: serde_json::from_str(&row.artists).map_err(|_| AuthFailure::Unavailable)?,
            kind: row.r#type,
            release_date: row.release_date,
            date_precision: row.date_precision,
            cover_ref: row.cover_ref,
            discovery_id: row.discovery_id,
            discovery_artwork: row.discovery_artwork,
        })
    }
}

#[derive(Serialize)]
struct ReleasePage {
    items: Vec<Release>,
    has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

#[derive(sqlx::FromRow)]
struct PlacementRow {
    disc: i64,
    position: i64,
    track_number: Option<String>,
    #[sqlx(flatten)]
    recording: RecordingRow,
}

pub(super) async fn get_artist(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(artist_id) = path.map_err(|_| AuthFailure::Validation)?;

    let mut transaction = catalog.database.begin().await?;
    require_active(&mut *transaction, &headers).await?;
    let requested_id = artist_id.to_string();
    let artist_id =
        super::artist_identity_groups::canonical(&mut transaction, &requested_id).await?;
    #[derive(sqlx::FromRow)]
    struct Profile {
        id: String,
        name: String,
        country: Option<String>,
        aliases: String,
        discovery_id: Option<String>,
        artwork: Option<String>,
        biography: Option<String>,
        language: Option<String>,
    }
    let row: Option<Profile> = sqlx::query_as(
        "SELECT a.id, (SELECT name FROM canonical_artist_display_names WHERE id=a.id) AS name, a.country,
                (SELECT json_group_array(value ORDER BY sort_key, value)
                 FROM (
                     SELECT value, min(search_key) AS sort_key
                     FROM (
                         SELECT n.value, n.search_key FROM names n WHERE n.kind='artist' AND (
                             n.entity_id=a.id OR n.entity_id IN (
                                 SELECT member_id FROM artist_identity_members WHERE canonical_id=a.id
                             )
                         )
                         UNION
                         SELECT member.name, member.sort_key FROM artist_identity_members identity
                         JOIN artists member ON member.id=identity.member_id
                         WHERE identity.canonical_id=a.id
                     ) GROUP BY value
                 )) AS aliases,
                d.discovery_id, d.artwork,p.biography,p.language
         FROM artists a LEFT JOIN discovery_artist_identities d ON d.artist_id=a.id
          LEFT JOIN admin_artist_profiles p ON p.artist_id=coalesce(
            (SELECT manual.artist_id FROM admin_artist_profiles manual
             WHERE manual.artist_id=a.id OR manual.artist_id IN
               (SELECT member_id FROM artist_identity_members WHERE canonical_id=a.id)
             ORDER BY (manual.artist_id=a.id) DESC, manual.artist_id LIMIT 1),a.id)
         WHERE a.id = ?",
    )
    .bind(artist_id.as_deref().unwrap_or(&requested_id))
    .fetch_optional(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let artist = row
        .map(|p| -> Result<Artist, AuthFailure> {
            Ok(Artist {
                id: Uuid::parse_str(&p.id).map_err(|_| AuthFailure::Unavailable)?,
                name: p.name,
                country: p.country,
                discovery_id: p.discovery_id,
                artwork: p.artwork,
                biography: p.biography,
                language: p.language,
                alias_names: serde_json::from_str(&p.aliases)
                    .map_err(|_| AuthFailure::Unavailable)?,
            })
        })
        .transpose()?
        .ok_or(AuthFailure::ArtistNotFound)?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(artist)).into_response())
}

pub(super) async fn list_artist_releases(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(artist_id) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = page_limit(&query)?;

    let mut transaction = catalog.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let known: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM artists WHERE id = ?)")
        .bind(artist_id.to_string())
        .fetch_one(&mut *transaction)
        .await?;
    if known == 0 {
        return Err(AuthFailure::ArtistNotFound);
    }
    let requested_id = artist_id.to_string();
    let artist_id = super::artist_identity_groups::canonical(&mut transaction, &requested_id)
        .await?
        .unwrap_or(requested_id);
    let context = format!("artist-releases/{artist_id}/{}", account.user_id);
    let mut select = QueryBuilder::new(SELECT_RELEASE);
    select.push(
        " WHERE (EXISTS (
             SELECT 1 FROM release_credits rc
             WHERE rc.release_id = r.id
               AND coalesce((SELECT canonical_id FROM artist_identity_members WHERE member_id=rc.artist_id),rc.artist_id) = ",
    );
    select.push_bind(artist_id.to_string()).push(
        ") OR EXISTS (SELECT 1 FROM release_tracks rt
             JOIN recording_credits c ON c.recording_id = rt.recording_id
             WHERE rt.release_id = r.id
               AND coalesce((SELECT canonical_id FROM artist_identity_members WHERE member_id=c.artist_id),c.artist_id) = ",
    );
    select.push_bind(artist_id.to_string()).push(
        ")) AND NOT EXISTS(SELECT 1 FROM admin_catalog_entities e
             WHERE e.kind='release' AND e.entity_id=r.id AND e.archived_at IS NOT NULL)",
    );
    if let Some(decoded) = decode_cursor(&catalog, query.cursor, &context)? {
        let after: Uuid = serde_json::from_value(decoded).map_err(|_| AuthFailure::Validation)?;
        select.push(
            " AND (g.sort_key, g.id, r.release_date IS NULL, coalesce(r.release_date, ''), r.id) > (
                 SELECT g2.sort_key, g2.id, r2.release_date IS NULL, coalesce(r2.release_date, ''), r2.id
                 FROM releases r2 JOIN release_groups g2 ON g2.id = r2.group_id WHERE r2.id = ",
        );
        select.push_bind(after.to_string()).push(")");
    }
    select
        .push(
            " ORDER BY g.sort_key, g.id, r.release_date IS NULL, coalesce(r.release_date, ''), r.id LIMIT ",
        )
        .push_bind(i64::from(limit) + 1);
    let mut rows = select
        .build_query_as::<ReleaseRow>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let items = rows
        .into_iter()
        .map(Release::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let next_cursor = if has_more {
        let id = items.last().ok_or(AuthFailure::Unavailable)?.id;
        Some(encode_cursor(&catalog, json!(id), &context)?)
    } else {
        None
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(ReleasePage {
            items,
            has_more,
            next_cursor,
        }),
    )
        .into_response())
}

pub(super) async fn get_release(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(release_id) = path.map_err(|_| AuthFailure::Validation)?;

    let mut transaction = catalog.database.begin().await?;
    require_active(&mut *transaction, &headers).await?;
    let row = QueryBuilder::new(SELECT_RELEASE)
        .push(" WHERE r.id = ")
        .push_bind(release_id.to_string())
        .build_query_as::<ReleaseRow>()
        .fetch_optional(&mut *transaction)
        .await?;
    let release = row
        .map(Release::try_from)
        .transpose()?
        .ok_or(AuthFailure::ReleaseNotFound)?;
    transaction.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(release)).into_response())
}

pub(super) async fn list_release_recordings(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(release_id) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = page_limit(&query)?;

    let mut transaction = catalog.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let known: i64 = sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM releases WHERE id = ?)")
        .bind(release_id.to_string())
        .fetch_one(&mut *transaction)
        .await?;
    if known == 0 {
        return Err(AuthFailure::ReleaseNotFound);
    }
    let context = format!("release-recordings/{release_id}/{}", account.user_id);
    let mut select = QueryBuilder::new(SELECT_PLACED_TRACK);
    select
        .push(" JOIN release_tracks rt ON rt.recording_id = r.id WHERE rt.release_id = ")
        .push_bind(release_id.to_string())
        .push(" AND r.merged_to IS NULL");
    if let Some(decoded) = decode_cursor(&catalog, query.cursor, &context)? {
        let [disc, position]: [i64; 2] =
            serde_json::from_value(decoded).map_err(|_| AuthFailure::Validation)?;
        select
            .push(" AND (rt.disc, rt.position) > (")
            .push_bind(disc)
            .push(", ")
            .push_bind(position)
            .push(")");
    }
    select
        .push(" ORDER BY rt.disc, rt.position LIMIT ")
        .push_bind(i64::from(limit) + 1);
    let mut rows = select
        .build_query_as::<PlacementRow>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let tail = rows
        .last()
        .map(|row| json!([row.disc, row.position]))
        .ok_or(AuthFailure::Unavailable);
    let items = rows
        .into_iter()
        .map(|row| {
            let mut track = Track::try_from(row.recording)?;
            track.disc = Some(row.disc);
            track.position = Some(row.position);
            track.track_number = row.track_number;
            Ok::<_, AuthFailure>(track)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let next_cursor = if has_more {
        Some(encode_cursor(&catalog, tail?, &context)?)
    } else {
        None
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(TrackPage {
            items,
            has_more,
            next_cursor,
        }),
    )
        .into_response())
}

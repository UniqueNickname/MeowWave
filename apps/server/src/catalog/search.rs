use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizer;
use std::{collections::HashMap, net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::QueryRejection, ConnectInfo, Query, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use icu_properties::{
    props::{GeneralCategory, GeneralCategoryGroup},
    CodePointMapData,
};
use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, SqliteConnection};
use uuid::Uuid;

use crate::auth::{local_peer, open_sealed, require_active, seal, AuthFailure};

use super::{
    releases::{Release, ReleaseRow, SELECT_RELEASE},
    Artist, Catalog, RecordingRow, Track, SELECT_TRACK,
};

mod local;

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "lowercase")]
enum SearchKind {
    Artist,
    Recording,
    Release,
}

impl SearchKind {
    fn as_str(&self) -> &'static str {
        match self {
            Self::Artist => "artist",
            Self::Recording => "recording",
            Self::Release => "release",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SearchQuery {
    q: String,
    kind: Option<SearchKind>,
    cursor: Option<String>,
    limit: Option<u16>,
    external: Option<bool>,
    exact: Option<bool>,
    // Older clients requested the optional external catalog. The flag now
    // opts into exact canonical lookup only; it never opens an external DB.
    #[serde(rename = "local")]
    legacy_local: Option<bool>,
}

#[derive(Clone, Deserialize, Serialize, sqlx::FromRow)]
struct Hit {
    priority: i64,
    kind: String,
    entity_id: String,
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
enum SearchItem {
    Artist { artist: Artist },
    Recording { recording: Track },
    Release { release: Release },
}

#[derive(Serialize)]
struct SearchPage {
    items: Vec<SearchItem>,
    has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

pub(super) async fn search_catalog(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    query: Result<Query<SearchQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let search = fts_query(&query.q).ok_or(AuthFailure::Validation)?;
    let kind = query.kind.as_ref().map(SearchKind::as_str);
    let mut transaction = catalog.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    // Preserve the ordinary full-text contract. Only opt-in exact lookup
    // (or the explicit MBID namespace) may bypass the published search index.
    let wants_exact =
        query.exact.or(query.legacy_local).unwrap_or(false) || query.q.trim().starts_with("mbid:");
    if wants_exact && local::is_exact(&query.q) {
        let page = local::search(
            &catalog,
            &mut transaction,
            &account.user_id,
            query,
            &search,
            limit,
        )
        .await?;
        transaction.commit().await?;
        return Ok(([(header::CACHE_CONTROL, "no-store")], Json(page)).into_response());
    }
    let context = serde_json::json!([
        "search/v1",
        account.user_id,
        search,
        kind,
        query.external.unwrap_or(false)
    ])
    .to_string();
    let after: Option<Hit> = query
        .cursor
        .as_deref()
        .map(|cursor| {
            if cursor.len() > 4096 {
                return Err(AuthFailure::Validation);
            }
            let bytes = URL_SAFE_NO_PAD
                .decode(cursor)
                .map_err(|_| AuthFailure::Validation)?;
            let value = open_sealed(&catalog.cursor_cipher, &bytes, context.as_bytes())
                .map_err(|_| AuthFailure::Validation)?;
            serde_json::from_value(value).map_err(|_| AuthFailure::Validation)
        })
        .transpose()?;

    let mut hits = sqlx::query_as::<_, Hit>(
        "WITH matches AS (
             SELECT rowid, 1 AS priority FROM catalog_search_index WHERE catalog_search_index MATCH ?1
             UNION ALL
             SELECT rowid, 0 FROM catalog_search_index WHERE catalog_search_index MATCH ?2
         ), ranked AS (
             SELECT d.kind, coalesce(i.canonical_id,d.entity_id) AS entity_id, min(m.priority) AS priority
             FROM matches m JOIN catalog_search_documents d ON d.row_id = m.rowid
             LEFT JOIN artist_identity_members i ON d.kind='artist' AND i.member_id=d.entity_id
             WHERE (?3 IS NULL OR d.kind = ?3)
               AND NOT EXISTS (SELECT 1 FROM admin_catalog_entities e
                    WHERE e.kind=d.kind AND e.entity_id IN (d.entity_id, i.canonical_id) AND e.archived_at IS NOT NULL)
             GROUP BY d.kind, coalesce(i.canonical_id,d.entity_id)
         )
         SELECT priority, kind, entity_id FROM ranked
         WHERE (?4 IS NULL OR (priority, kind, entity_id) > (?4, ?5, ?6))
         ORDER BY priority, kind, entity_id LIMIT ?7",
    )
    .bind(&search)
    .bind(format!("canonical : ({search})"))
    .bind(kind)
    .bind(after.as_ref().map(|hit| hit.priority))
    .bind(after.as_ref().map(|hit| hit.kind.as_str()))
    .bind(after.as_ref().map(|hit| hit.entity_id.as_str()))
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;

    let has_more = hits.len() > usize::from(limit);
    hits.truncate(usize::from(limit));
    let items = load_items(&mut transaction, &hits).await?;
    transaction.commit().await?;
    let next_cursor = if has_more {
        let last = hits.last().ok_or(AuthFailure::Unavailable)?;
        let value = serde_json::to_value(last).map_err(|_| AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(&catalog.cursor_cipher, &value, context.as_bytes())?))
    } else {
        None
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(SearchPage {
            items,
            has_more,
            next_cursor,
        }),
    )
        .into_response())
}

fn fts_query(query: &str) -> Option<String> {
    if query.chars().count() > 200 || query.chars().any(char::is_control) {
        return None;
    }
    let canonical = search_key(query);
    let categories = CodePointMapData::<GeneralCategory>::new();
    let terms = canonical
        .split(|ch| {
            let category = categories.get(ch);
            !GeneralCategoryGroup::Letter.contains(category)
                && !GeneralCategoryGroup::Number.contains(category)
                && !GeneralCategoryGroup::Mark.contains(category)
        })
        .filter(|term| !term.is_empty())
        .map(|term| format!("\"{term}\"*"))
        .collect::<Vec<_>>();
    (1..=24).contains(&terms.len()).then(|| terms.join(" AND "))
}

async fn load_items(
    database: &mut SqliteConnection,
    hits: &[Hit],
) -> Result<Vec<SearchItem>, AuthFailure> {
    let recording_ids: Vec<&str> = hits
        .iter()
        .filter(|hit| hit.kind == "recording")
        .map(|hit| hit.entity_id.as_str())
        .collect();
    let artist_ids: Vec<&str> = hits
        .iter()
        .filter(|hit| hit.kind == "artist")
        .map(|hit| hit.entity_id.as_str())
        .collect();
    let release_ids: Vec<&str> = hits
        .iter()
        .filter(|hit| hit.kind == "release")
        .map(|hit| hit.entity_id.as_str())
        .collect();
    let mut recordings = HashMap::new();
    if !recording_ids.is_empty() {
        let mut select = QueryBuilder::new(SELECT_TRACK);
        select
            .push(" WHERE r.id IN (SELECT value FROM json_each(")
            .push_bind(serde_json::json!(recording_ids).to_string())
            .push("))");
        for row in select
            .build_query_as::<RecordingRow>()
            .fetch_all(&mut *database)
            .await?
        {
            let track = Track::try_from(row)?;
            recordings.insert(track.id.to_string(), track);
        }
    }
    let mut artists = HashMap::new();
    if !artist_ids.is_empty() {
        let rows: Vec<super::projection::ArtistRow> = sqlx::query_as(
            "SELECT a.id, coalesce(p.display_name,a.name), a.country,
                    (SELECT json_group_array(n.value ORDER BY n.search_key, n.id)
                     FROM names n WHERE n.kind = 'artist' AND n.entity_id = a.id),
                    d.discovery_id, d.artwork
             FROM artists a LEFT JOIN discovery_artist_identities d ON d.artist_id=a.id
             LEFT JOIN admin_artist_profiles p ON p.artist_id=a.id WHERE a.id IN (SELECT value FROM json_each(?))",
        )
        .bind(serde_json::json!(artist_ids).to_string())
        .fetch_all(&mut *database)
        .await?;
        for (id, name, country, aliases, discovery_id, artwork) in rows {
            artists.insert(
                id.clone(),
                Artist {
                    id: Uuid::parse_str(&id).map_err(|_| AuthFailure::Unavailable)?,
                    name,
                    country,
                    discovery_id,
                    artwork,
                    biography: None,
                    language: None,
                    alias_names: serde_json::from_str(&aliases)
                        .map_err(|_| AuthFailure::Unavailable)?,
                },
            );
        }
    }
    let mut releases = HashMap::new();
    if !release_ids.is_empty() {
        let mut select = QueryBuilder::new(SELECT_RELEASE);
        select
            .push(" WHERE r.id IN (SELECT value FROM json_each(")
            .push_bind(serde_json::json!(release_ids).to_string())
            .push("))");
        for row in select
            .build_query_as::<ReleaseRow>()
            .fetch_all(&mut *database)
            .await?
        {
            let release = Release::try_from(row)?;
            releases.insert(release.id.to_string(), release);
        }
    }
    hits.iter()
        .map(|hit| match hit.kind.as_str() {
            "recording" => {
                let recording = recordings
                    .remove(&hit.entity_id)
                    .ok_or(AuthFailure::Unavailable)?;
                Ok(SearchItem::Recording { recording })
            }
            "artist" => {
                let artist = artists
                    .remove(&hit.entity_id)
                    .ok_or(AuthFailure::Unavailable)?;
                Ok(SearchItem::Artist { artist })
            }
            _ => {
                let release = releases
                    .remove(&hit.entity_id)
                    .ok_or(AuthFailure::Unavailable)?;
                Ok(SearchItem::Release { release })
            }
        })
        .collect()
}

pub(crate) fn search_key(value: &str) -> String {
    let normalizer = ComposingNormalizer::new_nfkc();
    let normalized = normalizer.normalize(value);
    let folded = CaseMapper::new().fold_string(&normalized);
    normalizer
        .normalize(&folded)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

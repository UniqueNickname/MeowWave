use std::{collections::HashSet, net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        ConnectInfo, Path, Query, State,
    },
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::{local_peer, require_active, AuthFailure};

use super::{
    releases::{decode_cursor, encode_cursor, page_limit, PageQuery},
    resolve_track, Catalog, Track,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SourceInput {
    provider: String,
    external_key: String,
}

impl SourceInput {
    pub(super) fn is_valid(&self) -> bool {
        match self.provider.as_str() {
            "youtube" => {
                self.external_key.len() == 11
                    && self
                        .external_key
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
            }
            "soundcloud" | "hitmos_fm" => {
                (1..=20).contains(&self.external_key.len())
                    && !self.external_key.starts_with('0')
                    && self.external_key.bytes().all(|byte| byte.is_ascii_digit())
            }
            _ => false,
        }
    }

    pub(super) async fn find(
        &self,
        database: &mut SqliteConnection,
    ) -> Result<Option<String>, sqlx::Error> {
        sqlx::query_scalar(
            "SELECT recording_id FROM recording_sources WHERE provider = ? AND external_key = ?",
        )
        .bind(&self.provider)
        .bind(&self.external_key)
        .fetch_optional(database)
        .await
    }

    pub(super) async fn mark_playable(
        &self,
        database: &mut SqliteConnection,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO playback_source_observations (source_id, observed_at)
             SELECT id, CAST(unixepoch('subsec') * 1000 AS INTEGER) FROM recording_sources
             WHERE provider = ? AND external_key = ?
             ON CONFLICT(source_id) DO UPDATE SET observed_at = excluded.observed_at",
        )
        .bind(&self.provider)
        .bind(&self.external_key)
        .execute(database)
        .await?;
        Ok(())
    }

    pub(super) async fn insert(
        &self,
        database: &mut SqliteConnection,
        recording: &str,
    ) -> Result<(), sqlx::Error> {
        sqlx::query(
            "INSERT INTO recording_sources (id, recording_id, provider, external_key)
             VALUES (?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(recording)
        .bind(&self.provider)
        .bind(&self.external_key)
        .execute(database)
        .await?;
        Ok(())
    }
}

#[derive(sqlx::FromRow, Serialize)]
struct Source {
    id: String,
    provider: String,
    external_key: String,
    capability: String,
    availability: String,
    entitlement: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    last_success_at: Option<i64>,
}

#[derive(Serialize)]
struct Page {
    items: Vec<Source>,
    has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

pub(super) async fn list(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(recording) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = page_limit(&query)?;
    let mut transaction = catalog.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let track = resolve_track(&mut transaction, &recording.to_string())
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    let context = format!("sources/{}/{}", account.user_id, track.id);
    let after = decode_cursor(&catalog, query.cursor, &context)?
        .map(serde_json::from_value::<Uuid>)
        .transpose()
        .map_err(|_| AuthFailure::Validation)?;
    // Include descriptors attached to redirected recordings without changing their identity.
    let mut items: Vec<Source> = sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
             SELECT ?1 UNION SELECT r.id FROM recordings r
             JOIN linked ON r.merged_to = linked.id
         )
         SELECT s.id, s.provider, s.external_key, 'both' AS capability,
                'unknown' AS availability, 'user_permission_required' AS entitlement,
                o.observed_at AS last_success_at
         FROM recording_sources s JOIN linked ON linked.id = s.recording_id
         LEFT JOIN playback_source_observations o ON o.source_id = s.id
         WHERE (?2 IS NULL OR
            (-coalesce(o.observed_at, 0), s.id) > (
                -coalesce((SELECT observed_at FROM playback_source_observations WHERE source_id=?2), 0),
                ?2
            ))
         ORDER BY coalesce(o.observed_at, 0) DESC, s.id LIMIT ?3",
    )
    .bind(track.id.to_string())
    .bind(after.map(|id| id.to_string()))
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;
    let has_more = items.len() > usize::from(limit);
    items.truncate(usize::from(limit));
    let next_cursor = if has_more {
        let last = items.last().ok_or(AuthFailure::Unavailable)?;
        Some(encode_cursor(
            &catalog,
            serde_json::json!(last.id),
            &context,
        )?)
    } else {
        None
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Page {
            items,
            has_more,
            next_cursor,
        }),
    )
        .into_response())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct LookupQuery {
    provider: String,
    external_keys: String,
}

#[derive(Serialize)]
struct SourceMatch {
    external_key: String,
    recording: Track,
}

#[derive(Serialize)]
struct Matches {
    items: Vec<SourceMatch>,
}

pub(super) async fn lookup(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    query: Result<Query<LookupQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    if query.external_keys.len() > 1049 {
        return Err(AuthFailure::Validation);
    }
    let keys = query.external_keys.split(',').collect::<Vec<_>>();
    if !(1..=50).contains(&keys.len()) || keys.iter().collect::<HashSet<_>>().len() != keys.len() {
        return Err(AuthFailure::Validation);
    }
    let sources = keys
        .into_iter()
        .map(|key| SourceInput {
            provider: query.provider.clone(),
            external_key: key.to_owned(),
        })
        .collect::<Vec<_>>();
    if sources.iter().any(|source| !source.is_valid()) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = catalog.database.begin().await?;
    require_active(&mut *transaction, &headers).await?;
    let mut items = Vec::new();
    for source in sources {
        let Some(id) = source.find(&mut transaction).await? else {
            continue;
        };
        if let Some(recording) = resolve_track(&mut transaction, &id).await? {
            items.push(SourceMatch {
                external_key: source.external_key,
                recording,
            });
        }
    }
    transaction.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Matches { items }),
    )
        .into_response())
}

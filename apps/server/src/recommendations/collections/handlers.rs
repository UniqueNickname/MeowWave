// Строка снимка подборки: id, вид, слот, состояние, опубликовано, шаблон, переменные заголовка.

use crate::auth::{iso_time, local_peer, now_ms, require_active, seal, AuthFailure};
use crate::recommendations::collections::ensure_runs;
use crate::recommendations::models::{CollectionItemQuery, CollectionKind, CollectionPage};
use crate::recommendations::pagination::decode_cursor;
use crate::recommendations::pipeline::ScoringSource;
use crate::recommendations::responses::{item_json, page, response};
use crate::recommendations::snapshot_retry::retry_snapshot;
use crate::recommendations::Recommendations;
use axum::extract::rejection::PathRejection;
use axum::extract::rejection::QueryRejection;
use axum::extract::ConnectInfo;
use axum::extract::Path;
use axum::extract::Query;
use axum::extract::State;
use axum::http::HeaderMap;
use axum::http::StatusCode;
use axum::response::Response;
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde_json::json;
use serde_json::Value;
use sqlx::Acquire;
use std::net::SocketAddr;
use std::sync::Arc;
use uuid::Uuid;

pub(crate) type CollectionRow = (
    String,
    String,
    String,
    String,
    i64,
    Option<String>,
    Option<String>,
    String,
    Option<String>,
);

#[derive(sqlx::FromRow)]
struct CollectionTrackRow {
    rank: i64,
    recording_id: String,
    release_id: Option<String>,
    group_id: Option<String>,
    scoring_source: Option<String>,
}

pub(crate) async fn list_collections(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    query: Result<Query<CollectionPage>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    retry_snapshot(|_| collections_attempt(&state, &headers, &query)).await
}

async fn collections_attempt(
    state: &Recommendations,
    headers: &HeaderMap,
    query: &CollectionPage,
) -> Result<Response, AuthFailure> {
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let kind = match query.kind.as_deref() {
        None => None,
        Some(value) => Some(
            value
                .parse::<CollectionKind>()
                .map_err(|_| AuthFailure::Validation)?,
        ),
    };
    let mut transaction = state.database.begin().await?;
    let account = require_active(&mut *transaction, headers).await?;
    if !state.scheduled_only {
        let now = now_ms().ok_or(AuthFailure::Unavailable)?;
        let mut generation = transaction.begin().await?;
        match ensure_runs(&mut generation, &account, kind, now).await {
            Ok(()) => generation.commit().await?,
            Err(error) => {
                generation.rollback().await?;
                if matches!(error, AuthFailure::DatabaseSnapshotBusy) {
                    return Err(error);
                }
                let previous: bool = sqlx::query_scalar(
                    "SELECT EXISTS(SELECT 1 FROM recommendation_runs
                     WHERE user_id = ?1 AND kind <> 'radio_seeds' AND (?2 IS NULL OR kind = ?2)
                       AND state IN ('ready', 'partial'))",
                )
                .bind(&account.user_id)
                .bind(kind.map(CollectionKind::as_str))
                .fetch_one(&mut *transaction)
                .await?;
                if !previous {
                    return Err(error);
                }
            }
        }
    }
    let context = format!("recommendation-collections/{}", account.user_id);
    let (before, before_id): (i64, String) =
        decode_cursor(&state.cursor, query.cursor.as_deref(), &context)?
            .unwrap_or((i64::MAX, String::new()));
    let kind = kind.map(CollectionKind::as_str);
    let mut rows: Vec<CollectionRow> = sqlx::query_as(
        "SELECT id, kind, slot, state, published_at, template_id, title_vars, config_version, series_id
             FROM recommendation_current_runs
             WHERE user_id = ? AND kind <> 'radio_seeds' AND (kind = ? OR ? IS NULL) AND (published_at, id) < (?, ?)
               AND (? IS NOT 'acoustic' OR EXISTS (
                 SELECT 1 FROM recommendation_acoustic_series a
                 WHERE a.user_id=recommendation_current_runs.user_id
                 AND a.id=recommendation_current_runs.series_id
                 AND a.active_slot=recommendation_current_runs.slot
                 AND a.active_revision=recommendation_current_runs.generation_revision))
             ORDER BY published_at DESC, id DESC LIMIT ?",
    )
    .bind(&account.user_id)
    .bind(kind)
    .bind(kind)
    .bind(before)
    .bind(&before_id)
    .bind(kind)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        let payload = json!([last.4, last.0]);
        Some(URL_SAFE_NO_PAD.encode(seal(&state.cursor, &payload, context.as_bytes())?))
    } else {
        None
    };
    transaction.commit().await?;
    let items = rows
        .into_iter()
        .map(collection_json)
        .collect::<Result<Vec<_>, _>>()?;
    Ok(page(StatusCode::OK, items, next, has_more))
}

fn collection_json(row: CollectionRow) -> Result<Value, AuthFailure> {
    let (id, kind, slot, state, published_at, template_id, title_vars, config_version, series_id) =
        row;
    let mut item = json!({
        "id": id, "kind": kind, "slot": slot, "state": state,
        "published_at": iso_time(published_at)?, "config_version": config_version,
    });
    if let Some(series_id) = series_id {
        item["series_id"] = json!(series_id);
    }
    if let Some(template_id) = template_id {
        item["template_id"] = json!(template_id);
    }
    if let Some(title_vars) = title_vars {
        item["title_vars"] =
            serde_json::from_str(&title_vars).map_err(|_| AuthFailure::Unavailable)?;
    }
    Ok(item)
}

pub(crate) async fn read_collection_metadata(
    db: &mut sqlx::SqliteConnection,
    owner: &str,
    id: &str,
) -> Result<Option<Value>, AuthFailure> {
    let row: Option<CollectionRow> = sqlx::query_as(
        "SELECT id, kind, slot, state, published_at, template_id, title_vars, config_version, series_id
         FROM recommendation_runs WHERE id = ? AND user_id = ? AND kind <> 'radio_seeds'",
    )
    .bind(id)
    .bind(owner)
    .fetch_optional(db)
    .await?;
    row.map(collection_json).transpose()
}

pub(crate) async fn list_collection_items(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<Recommendations>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<CollectionItemQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(collection_id) = path.map_err(|_| AuthFailure::Validation)?;
    let collection_id = collection_id.to_string();
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let mut transaction = state.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let row: CollectionRow = sqlx::query_as(
        "SELECT id, kind, slot, state, published_at, template_id, title_vars, config_version, series_id
         FROM recommendation_runs WHERE id = ? AND user_id = ? AND kind <> 'radio_seeds'",
    )
    .bind(&collection_id)
    .bind(&account.user_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AuthFailure::RecommendationNotFound)?;
    let release_revision: Option<i64> = sqlx::query_scalar(
        "SELECT CASE WHEN kind = 'daily_mix' THEN published_at ELSE release_catalog_revision END
         FROM recommendation_runs WHERE id = ? AND kind <> 'radio_seeds'",
    )
    .bind(&collection_id)
    .fetch_one(&mut *transaction)
    .await?;
    let home = query.view.is_some();
    let weekly = row.1 == "weekly_releases";
    if home && !weekly {
        return Err(AuthFailure::Validation);
    }
    let scope = if home {
        "recommendation-home-items"
    } else {
        "recommendation-items"
    };
    let mut context = format!("{scope}/{}/{}", account.user_id, collection_id);
    if let Some(revision) = release_revision {
        context.push('/');
        context.push_str(&revision.to_string());
    }
    let before =
        decode_cursor::<i64>(&state.cursor, query.cursor.as_deref(), &context)?.unwrap_or(-1);
    let (from, today) = if weekly {
        super::weekly::window(&row.2)?
    } else {
        (String::new(), String::new())
    };
    let mut rows: Vec<CollectionTrackRow> = sqlx::query_as(
        "WITH items AS (
            SELECT CASE WHEN ?1 THEN i.home_position ELSE i.position END AS rank, i.recording_id, i.scoring_source,
                coalesce(i.release_id,
                    (SELECT t.release_id FROM release_tracks t
                     WHERE t.recording_id = i.recording_id ORDER BY t.release_id LIMIT 1)) AS release_id
            FROM recommendation_run_items i WHERE i.run_id = ?2
         )
         SELECT i.rank, i.recording_id, i.release_id, g.id AS group_id, i.scoring_source
         FROM items i LEFT JOIN releases r ON r.id = i.release_id
         LEFT JOIN release_groups g ON g.id = r.group_id
         WHERE i.rank > ?3 AND (NOT ?4 OR (g.date_precision = 'day' AND g.first_date BETWEEN ?5 AND ?6))
         ORDER BY i.rank LIMIT ?7",
    )
    .bind(home)
    .bind(&collection_id)
    .bind(before)
    .bind(weekly)
    .bind(&from)
    .bind(&today)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let next = if has_more {
        let position = rows.last().ok_or(AuthFailure::Unavailable)?.rank;
        let payload = json!(position);
        Some(URL_SAFE_NO_PAD.encode(seal(&state.cursor, &payload, context.as_bytes())?))
    } else {
        None
    };
    let mut items = rows
        .into_iter()
        .map(|row| {
            let scoring = row
                .scoring_source
                .as_deref()
                .map(serde_json::from_str::<ScoringSource>)
                .transpose()
                .map_err(|_| AuthFailure::Unavailable)?
                .unwrap_or_default();
            let mut item = item_json(row.rank, row.recording_id, row.release_id, &scoring);
            if let Some(group) = row.group_id {
                item["release_group_id"] = json!(group);
            }
            Ok(item)
        })
        .collect::<Result<Vec<_>, AuthFailure>>()?;
    super::super::responses::hydrate_items(&mut transaction, &mut items).await?;
    transaction.commit().await?;
    let mut body = json!({
        "items": items, "has_more": has_more, "collection": collection_json(row)?,
    });
    if let Some(next) = next {
        body["next_cursor"] = json!(next);
    }
    Ok(response(StatusCode::OK, body))
}

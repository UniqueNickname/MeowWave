use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{
        rejection::{JsonRejection, QueryRejection},
        ConnectInfo, Query, State,
    },
    http::{HeaderMap, StatusCode},
    response::Response,
    Json,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::AdminState;
use crate::auth::{idempotency_key, local_peer, now_ms, require_admin, seal, AuthFailure};
use crate::operations::{audit, decode_cursor, digest_of, replay_guard, respond, save_receipt};
use crate::recommendations::tuning::{self, Tuning};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct HistoryQuery {
    limit: Option<u8>,
    cursor: Option<String>,
}

#[derive(sqlx::FromRow, Serialize)]
struct HistoryRow {
    #[serde(skip)]
    seq: i64,
    kind: String,
    revision: i64,
    attempt: i64,
    outcome: String,
    scheduled_ms: i64,
    queued_ms: Option<i64>,
    start_ms: Option<i64>,
    finish_ms: Option<i64>,
    queue_wait_ms: Option<i64>,
    wall_ms: Option<i64>,
    process_cpu_ms: Option<i64>,
    process_peak_rss_bytes: Option<i64>,
    #[serde(serialize_with = "serialize_summary")]
    theme_summary: Option<String>,
}

fn serialize_summary<S: serde::Serializer>(
    value: &Option<String>,
    serializer: S,
) -> Result<S::Ok, S::Error> {
    value
        .as_deref()
        .map(serde_json::from_str::<Value>)
        .transpose()
        .map_err(serde::ser::Error::custom)?
        .serialize(serializer)
}

async fn recent_revisions(
    tx: &mut sqlx::SqliteConnection,
    actor: &str,
) -> Result<Vec<Value>, AuthFailure> {
    // Project diagnostics only; the stored evidence also contains internal
    // generation context which must not become part of this API by accident.
    let rows: Vec<String> = sqlx::query_scalar(
        "SELECT json_object(
            'kind',kind,'revision',generation_revision,'outcome',state,'published_ms',published_at,
            'counts',json_extract(generation_evidence,'$.candidate_counts'),
            'selected_scoring',json_extract(generation_evidence,'$.selected_scoring'),
            'catalog',json_extract(generation_evidence,'$.catalog'),
            'embedding_coverage',json_extract(generation_evidence,'$.policy.embedding_coverage'),
            'tuning_revision',json_extract(generation_evidence,'$.policy.tuning_revision'),
            'template_evidence',json_extract(generation_evidence,'$.policy.template_evidence'),
            'explanations',json_extract(generation_evidence,'$.policy.explanations'))
        FROM recommendation_runs WHERE user_id=? ORDER BY published_at DESC,id DESC LIMIT 6",
    )
    .bind(actor)
    .fetch_all(tx)
    .await?;
    rows.iter()
        .map(|row| serde_json::from_str(row).map_err(|_| AuthFailure::Unavailable))
        .collect()
}

pub(super) async fn history(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    query: Result<Query<HistoryQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = usize::from(query.limit.unwrap_or(20));
    if !(1..=40).contains(&limit) {
        return Err(AuthFailure::Validation);
    }
    let mut tx = state.database.begin().await?;
    let (actor, _) = require_admin(&mut *tx, &headers).await?;
    let context = actor.as_bytes();
    let cursor =
        match decode_cursor(&state.recommendation_history_cursor, query.cursor, context).await? {
            Value::Null => i64::MAX,
            Value::Number(number) => number
                .as_i64()
                .filter(|n| *n > 0)
                .ok_or(AuthFailure::Validation)?,
            _ => return Err(AuthFailure::Validation),
        };
    let mut rows: Vec<HistoryRow> = sqlx::query_as(
        "SELECT seq,kind,revision,attempt,outcome,scheduled_ms,queued_ms,start_ms,finish_ms,
                CASE WHEN attempt=1 AND queued_ms<=start_ms THEN start_ms-queued_ms END AS queue_wait_ms,
                CASE WHEN start_ms<=finish_ms THEN finish_ms-start_ms END AS wall_ms, process_cpu_ms, process_peak_rss_bytes, theme_summary
           FROM recommendation_job_history
          WHERE owner=? AND seq<? ORDER BY seq DESC LIMIT ?",
    )
    .bind(&actor)
    .bind(cursor)
    .bind(limit as i64 + 1)
    .fetch_all(&mut *tx)
    .await?;
    let revisions = if cursor == i64::MAX {
        recent_revisions(&mut tx, &actor).await?
    } else {
        Vec::new()
    };
    tx.commit().await?;
    let has_more = rows.len() > limit;
    rows.truncate(limit);
    let next_cursor = if has_more {
        let last = rows.last().ok_or(AuthFailure::Unavailable)?;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &state.recommendation_history_cursor,
            &json!(last.seq),
            context,
        )?))
    } else {
        None
    };
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "items": rows, "next_cursor": next_cursor, "has_more": has_more, "revisions": revisions,
            "measurement_scope": "attempt_timestamps",
            "unmeasured": ["sql_queries", "external_requests", "cache_hits"]
        })),
    ))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Change {
    version: i64,
    config: Option<Tuning>,
    #[serde(default)]
    reset: bool,
}

impl Change {
    fn validate(&self) -> Result<(), AuthFailure> {
        if self.version < 0 || self.config.is_some() == self.reset {
            return Err(AuthFailure::Validation);
        }
        if let Some(config) = self.config {
            config.validate()?;
        }
        Ok(())
    }
}

pub(super) async fn read_tuning(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let (version, config) = tuning::read(&mut tx).await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "version":version,"config":config,"defaults":Tuning::default()
        })),
    ))
}

pub(super) async fn preview_tuning(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<Change>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let mut tx = state.database.begin().await?;
    require_admin(&mut *tx, &headers).await?;
    let Json(change) = input.map_err(|_| AuthFailure::Validation)?;
    change.validate()?;
    let (version, _) = tuning::read(&mut tx).await?;
    if version != change.version {
        return Err(AuthFailure::SyncConflict);
    }
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "version":version,"config":change.config.unwrap_or_default(),"defaults":Tuning::default()
        })),
    ))
}

pub(super) async fn save_tuning(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(state): State<Arc<AdminState>>,
    headers: HeaderMap,
    input: Result<Json<Change>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let key = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let (actor, device) = require_admin(&mut *tx, &headers).await?;
    let Json(change) = input.map_err(|_| AuthFailure::Validation)?;
    change.validate()?;
    let body = serde_json::to_value(&change).map_err(|_| AuthFailure::Unavailable)?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let action = "recommendation_settings";
    let target = "ranking";
    if let Some((status, value)) = replay_guard(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        target,
        &body,
        now,
    )
    .await?
    {
        tx.commit().await?;
        return Ok(respond(status, value));
    }
    let version = tuning::write(&mut tx, change.version, change.config).await?;
    let result = json!({"version": version});
    audit(
        &mut tx,
        &actor,
        if change.reset {
            "reset_recommendation_ranking"
        } else {
            "update_recommendation_ranking"
        },
        action,
        target,
        &key,
        now,
    )
    .await?;
    let digest = digest_of(action, target, &body)?;
    save_receipt(
        &state.receipt_cipher,
        &mut tx,
        &actor,
        &device,
        &key,
        action,
        target,
        &digest,
        &result,
        StatusCode::OK,
        now,
    )
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(result)))
}

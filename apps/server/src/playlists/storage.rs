//! Authoritative, conservative protection evidence for client-side cleanup.
use std::{collections::HashSet, net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::QueryRejection, ConnectInfo, Query, State},
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use sqlx::SqliteConnection;
use uuid::Uuid;

use crate::auth::{local_peer, now_ms, require_active, AuthFailure};

use super::Library;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ProtectionQuery {
    recording_ids: String,
}

#[derive(Serialize)]
struct Entry {
    recording_id: Uuid,
    protected: bool,
}

#[derive(Serialize)]
struct Evidence {
    revision: String,
    observed_at_ms: i64,
    items: Vec<Entry>,
}

fn recording_ids(value: &str) -> Result<Vec<Uuid>, AuthFailure> {
    if value.len() > 3700 {
        return Err(AuthFailure::Validation);
    }
    let ids = value
        .split(',')
        .map(|id| Uuid::parse_str(id).map_err(|_| AuthFailure::Validation))
        .collect::<Result<Vec<_>, _>>()?;
    if !(1..=100).contains(&ids.len()) || ids.iter().collect::<HashSet<_>>().len() != ids.len() {
        return Err(AuthFailure::Validation);
    }
    Ok(ids)
}

pub(super) async fn protection(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(library): State<Arc<Library>>,
    headers: HeaderMap,
    query: Result<Query<ProtectionQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let ids = recording_ids(&query.recording_ids)?;
    let mut transaction = library.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let (epoch, user_revision, catalog_revision): (String, i64, i64) = sqlx::query_as(
        "SELECT s.epoch, coalesce(u.revision, 0), c.revision
         FROM sync_state s CROSS JOIN storage_catalog_revision c
         LEFT JOIN storage_user_revision u ON u.user_id = ?
         WHERE s.singleton = 1 AND c.singleton = 1",
    )
    .bind(&account.user_id)
    .fetch_one(&mut *transaction)
    .await?;
    let mut items = Vec::with_capacity(ids.len());
    for recording_id in ids {
        items.push(Entry {
            recording_id,
            protected: protected(&mut transaction, &account.user_id, recording_id).await?,
        });
    }
    let observed_at_ms = now_ms().ok_or(AuthFailure::Unavailable)?;
    transaction.commit().await?;
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(Evidence {
            revision: format!("{epoch}/{user_revision}/{catalog_revision}"),
            observed_at_ms,
            items,
        }),
    )
        .into_response())
}

async fn protected(
    database: &mut SqliteConnection,
    user: &str,
    recording: Uuid,
) -> Result<bool, sqlx::Error> {
    // An unknown/cyclic recording is never authorization to delete a local file.
    // Both canonical IDs and aliases participate in all three protection reasons.
    sqlx::query_scalar(
        "WITH RECURSIVE chain(id) AS (
             SELECT ?1 UNION SELECT r.merged_to FROM recordings r
             JOIN chain ON chain.id = r.id WHERE r.merged_to IS NOT NULL
         ), canonical(id) AS (
             SELECT r.id FROM recordings r JOIN chain ON chain.id = r.id
             WHERE r.merged_to IS NULL
         ), linked(id) AS (
             SELECT id FROM canonical UNION SELECT r.id FROM recordings r
             JOIN linked ON r.merged_to = linked.id
         )
         SELECT NOT EXISTS (SELECT 1 FROM canonical)
           OR EXISTS (SELECT 1 FROM likes l JOIN linked ON linked.id = l.entity_id
                      WHERE l.user_id = ?2 AND l.active = 1)
           OR EXISTS (SELECT 1 FROM playlist_items i JOIN linked ON linked.id = i.recording_id
                      JOIN playlists p ON p.id = i.playlist_id AND p.user_id = i.user_id
                      WHERE i.user_id = ?2 AND i.deleted_at IS NULL AND p.deleted_at IS NULL)
           OR EXISTS (SELECT 1 FROM saved_albums a JOIN releases r ON r.group_id = a.entity_id
                      JOIN release_tracks t ON t.release_id = r.id
                      JOIN linked ON linked.id = t.recording_id
                      WHERE a.user_id = ?2 AND a.active = 1)",
    )
    .bind(recording.to_string())
    .bind(user)
    .fetch_one(database)
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_duplicate_and_invalid_recordings() {
        let id = Uuid::new_v4();
        assert!(recording_ids(&format!("{id},{id}")).is_err());
        assert!(recording_ids("").is_err());
        assert!(recording_ids("not-an-id").is_err());
        assert_eq!(recording_ids(&id.to_string()).unwrap(), [id]);
    }
}

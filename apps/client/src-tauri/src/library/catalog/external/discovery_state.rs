use std::collections::HashMap;

use serde::Serialize;
use sqlx::{Connection, SqliteConnection};
use tauri::State;
use uuid::Uuid;

use super::{open_offline_database, AuthClient, AuthError, Recording};

const MAX_IDS: usize = 100;

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum DiscoveryState {
    Known { recording: Box<Recording> },
    Missing,
    Ambiguous,
    Unavailable,
}

enum Identity {
    Known(Uuid),
    Ambiguous,
}

async fn exact_ids(
    db: &mut SqliteConnection,
    device: Uuid,
    ids: &[String],
    prefer_managed: bool,
) -> Result<HashMap<String, Identity>, AuthError> {
    if ids.is_empty()
        || ids.len() > MAX_IDS
        || ids.iter().any(|id| {
            !(1..=20).contains(&id.len())
                || id.starts_with('0')
                || !id.bytes().all(|byte| byte.is_ascii_digit())
        })
    {
        return Err(AuthError::ValidationFailed);
    }
    let requested: HashMap<_, _> = ids
        .iter()
        .map(|id| {
            (
                id,
                Uuid::new_v5(
                    &Uuid::NAMESPACE_URL,
                    format!("meowwave/discovery/deezer/recording/{id}").as_bytes(),
                ),
            )
        })
        .collect();
    let rows: Vec<(String, i64, Option<String>)> = sqlx::query_as(
        "WITH RECURSIVE requested(discovery,id) AS MATERIALIZED (SELECT key,value FROM json_each(?1)),
         linked(discovery,id) AS (
           SELECT q.discovery,c.entity_id FROM requested q CROSS JOIN cached_entities c
             ON c.kind='recording' AND json_extract(c.payload,'$.metadata.discovery_id')=q.discovery
           UNION SELECT q.discovery,a.recording_id FROM requested q CROSS JOIN managed_audio a
             ON json_extract(a.catalog_payload,'$.metadata.discovery_id')=q.discovery
           UNION SELECT q.discovery,o.recording_id FROM requested q CROSS JOIN provider_observations o
             ON json_extract(o.display_metadata,'$.discovery_id')=q.discovery
             WHERE o.device_id=?2 AND o.recording_id IS NOT NULL
           UNION SELECT q.discovery,o.recording_id FROM requested q CROSS JOIN discovery_source_hints h
             ON CASE WHEN json_valid(h.candidate_key) THEN json_extract(h.candidate_key,'$[0]') END=q.discovery
             JOIN provider_observations o
             ON json_extract(h.payload,'$.provider')=o.provider
             AND json_extract(h.payload,'$.external_id')=o.external_key
             WHERE o.device_id=?2 AND o.recording_id IS NOT NULL
           UNION SELECT q.discovery,c.entity_id FROM requested q CROSS JOIN cached_entities c
             ON c.entity_id=q.id AND c.kind IN ('recording','recording_redirect')
           UNION SELECT l.discovery,json_extract(r.payload,'$.recording_id') FROM linked l
             CROSS JOIN cached_entities r ON r.entity_id=l.id AND r.kind='recording_redirect'
         ), terminal AS (
           SELECT discovery,id FROM linked WHERE id IS NOT NULL AND NOT EXISTS (
             SELECT 1 FROM cached_entities r WHERE r.kind='recording_redirect' AND r.entity_id=linked.id
           )
         ), counts AS (
           SELECT discovery,count(id) AS total,min(id) AS candidate
             FROM terminal GROUP BY discovery
         ), managed_aliases(discovery,canonical,id) AS (
           SELECT t.discovery,t.id,t.id FROM terminal t
             JOIN counts c ON c.discovery=t.discovery AND c.total>1 WHERE ?3
           UNION SELECT a.discovery,a.canonical,r.entity_id FROM managed_aliases a
             CROSS JOIN cached_entities r ON r.kind='recording_redirect'
               AND json_extract(r.payload,'$.recording_id')=a.id
         ), downloaded AS (
           SELECT a.discovery,count(DISTINCT a.canonical) AS total,min(a.canonical) AS candidate
             FROM managed_aliases a JOIN managed_audio f ON f.recording_id=a.id GROUP BY a.discovery
         )
         SELECT seen.discovery,CASE WHEN c.total=1 OR d.total=1 THEN 1 ELSE coalesce(c.total,0) END,
           CASE WHEN c.total=1 THEN c.candidate WHEN d.total=1 THEN d.candidate END
           FROM (SELECT DISTINCT discovery FROM linked) seen
           LEFT JOIN counts c ON c.discovery=seen.discovery
           LEFT JOIN downloaded d ON d.discovery=seen.discovery",
    )
    .bind(serde_json::json!(requested).to_string())
    .bind(device.to_string())
    .bind(prefer_managed)
    .fetch_all(db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    Ok(rows
        .into_iter()
        .map(|(discovery, count, id)| {
            let state = match (count, id.and_then(|id| Uuid::parse_str(&id).ok())) {
                (1, Some(id)) => Identity::Known(id),
                _ => Identity::Ambiguous,
            };
            (discovery, state)
        })
        .collect())
}

pub(super) async fn discovery_recording_id(
    db: &mut SqliteConnection,
    device: Uuid,
    discovery_id: &str,
) -> Result<Option<String>, AuthError> {
    Ok(
        match exact_ids(db, device, &[discovery_id.to_owned()], false)
            .await?
            .get(discovery_id)
        {
            Some(Identity::Known(id)) => Some(id.to_string()),
            _ => None,
        },
    )
}

/// Save an explicit like for a uniquely identified Discovery recording without
/// searching audio. Observations keep the intent until the canonical snapshot
/// contains the recording and the user's likes.
#[tauri::command]
pub(crate) async fn queue_discovery_like(
    state: State<'_, AuthClient>,
    discovery_id: String,
) -> Result<Option<Uuid>, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    let queued = queue_like(&mut db, session.device, discovery_id).await?;
    #[cfg(windows)]
    if queued.is_some() {
        state.wake.notice(crate::profile_work::wake::Lane::Reports);
    }
    Ok(queued)
}

pub(super) async fn queue_like(
    db: &mut SqliteConnection,
    device: Uuid,
    discovery_id: String,
) -> Result<Option<Uuid>, AuthError> {
    let unavailable = |_| AuthError::SyncStorageUnavailable;
    let mut tx = db
        .begin_with("BEGIN IMMEDIATE")
        .await
        .map_err(unavailable)?;
    let ids = exact_ids(&mut tx, device, &[discovery_id], true).await?;
    let Some(identity) = ids.values().next() else {
        return Ok(None);
    };
    let Identity::Known(canonical) = identity else {
        return Err(AuthError::SyncConflict);
    };
    let canonical = *canonical;
    let operation = Uuid::new_v4();
    let queued = match crate::library::likes::enqueue_in_transaction(
        &mut tx, canonical, operation, true,
    )
    .await
    {
        Ok(()) => true,
        Err(AuthError::SyncConflict) => {
            // The read model can know a saved recording before its catalog/like
            // snapshot arrives. Reuse only an observation of the same canonical
            // recording, including old IDs, and only on this device/profile.
            sqlx::query(
                "WITH RECURSIVE aliases(id) AS (
                   SELECT ?1 UNION SELECT r.entity_id FROM aliases a JOIN cached_entities r
                     ON r.kind='recording_redirect' AND json_extract(r.payload,'$.recording_id')=a.id
                 )
                 UPDATE provider_observations SET like_op=coalesce(like_op,?2)
                 WHERE operation_id=(
                   SELECT p.operation_id FROM provider_observations p JOIN aliases a ON a.id=p.recording_id
                   WHERE p.device_id=?3 ORDER BY p.like_op IS NULL,p.operation_id LIMIT 1
                 )",
            )
            .bind(canonical.to_string())
            .bind(operation.to_string())
            .bind(device.to_string())
            .execute(&mut *tx)
            .await
            .map_err(unavailable)?
            .rows_affected() == 1
        }
        Err(error) => return Err(error),
    };
    tx.commit().await.map_err(unavailable)?;
    Ok(queued.then_some(canonical))
}

/// Resolve exact aliases and attach the same local projection as the catalog.
#[tauri::command]
pub(crate) async fn discovery_track_states(
    state: State<'_, AuthClient>,
    discovery_ids: Vec<String>,
) -> Result<HashMap<String, DiscoveryState>, AuthError> {
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    let mut db = open_offline_database(&state, session).await?;
    let mut txn = db
        .begin()
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    read_states(&mut txn, session.device, &discovery_ids).await
}

pub(super) async fn read_states(
    db: &mut SqliteConnection,
    device: Uuid,
    ids: &[String],
) -> Result<HashMap<String, DiscoveryState>, AuthError> {
    // For a downloaded track, the one exact identity backed by local audio
    // is the recording being presented. If more than one saved version
    // remains after redirects, neither is selected.
    let matches = exact_ids(db, device, ids, true).await?;
    let mut canonical: Vec<_> = matches
        .values()
        .filter_map(|identity| match identity {
            Identity::Known(id) => Some(*id),
            Identity::Ambiguous => None,
        })
        .collect();
    canonical.sort_unstable();
    canonical.dedup();
    let records = if canonical.is_empty() {
        HashMap::new()
    } else {
        super::super::projection::read_batch(db, device, &canonical).await?
    };
    Ok(ids
        .iter()
        .map(|id| {
            let state = match matches.get(id) {
                Some(Identity::Known(key)) => records
                    .get(&key.to_string())
                    .map(|recording| DiscoveryState::Known {
                        recording: Box::new(recording.clone()),
                    })
                    .unwrap_or(DiscoveryState::Unavailable),
                Some(Identity::Ambiguous) => DiscoveryState::Ambiguous,
                None => DiscoveryState::Missing,
            };
            (id.clone(), state)
        })
        .collect())
}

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
             ON json_extract(h.candidate_key,'$[0]')=q.discovery JOIN provider_observations o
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
         )
         SELECT q.discovery,count(t.id),min(t.id) FROM requested q
           JOIN (SELECT DISTINCT discovery FROM linked) seen ON seen.discovery=q.discovery
           LEFT JOIN terminal t ON t.discovery=q.discovery GROUP BY q.discovery",
    )
    .bind(serde_json::json!(requested).to_string())
    .bind(device.to_string())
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
        match exact_ids(db, device, &[discovery_id.to_owned()])
            .await?
            .get(discovery_id)
        {
            Some(Identity::Known(id)) => Some(id.to_string()),
            _ => None,
        },
    )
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
    let matches = exact_ids(db, device, ids).await?;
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

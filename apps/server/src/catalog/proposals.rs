use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    Json,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{QueryBuilder, SqliteConnection};
use uuid::Uuid;

use crate::auth::{idempotency_key, local_peer, now_ms, require_active, AuthFailure};

use super::{
    resolve_track, search_key, sources::SourceInput, Catalog, RecordingRow, Track, SELECT_TRACK,
};

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct MetadataProposal {
    title: String,
    artists: Vec<String>,
    duration_ms: Option<i64>,
    version_kind: String,
    external_ids: Option<ExternalIds>,
    provenance: Provenance,
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<SourceInput>,
    #[serde(skip_serializing_if = "Option::is_none")]
    discovery_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    target_recording_id: Option<Uuid>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ExternalIds {
    mbid: Option<Uuid>,
    isrc: Option<String>,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Provenance {
    Manual,
    EmbeddedTags,
    NeutralExport,
    ProviderObservation,
}

impl Provenance {
    fn as_str(self) -> &'static str {
        match self {
            Self::Manual => "manual",
            Self::EmbeddedTags => "embedded_tags",
            Self::NeutralExport => "neutral_export",
            Self::ProviderObservation => "provider_observation",
        }
    }
}

impl MetadataProposal {
    fn is_valid(&self) -> bool {
        let valid_credits = if matches!(self.provenance, Provenance::ProviderObservation) {
            self.artists.is_empty()
                && self.source.is_some()
                && self.external_ids.is_none()
                && self.version_kind == "unknown"
        } else {
            (1..=20).contains(&self.artists.len())
        };
        let valid_discovery = self.discovery_id.as_ref().is_none_or(|id| {
            matches!(self.provenance, Provenance::ProviderObservation)
                && (1..=20).contains(&id.len())
                && !id.starts_with('0')
                && id.bytes().all(|byte| byte.is_ascii_digit())
        });
        valid_discovery
            && self.target_recording_id.is_none_or(|_| {
                matches!(self.provenance, Provenance::ProviderObservation)
                    && self.discovery_id.is_none()
                    && self.duration_ms.is_some()
            })
            && valid_label(&self.title, 300)
            && valid_credits
            && self.artists.iter().all(|artist| valid_label(artist, 128))
            && self.duration_ms.is_none_or(|duration| duration > 0)
            && valid_label(&self.version_kind, 64)
            && self.source.as_ref().is_none_or(SourceInput::is_valid)
            && self
                .external_ids
                .as_ref()
                .and_then(|ids| ids.isrc.as_deref())
                .is_none_or(valid_isrc)
    }
}

pub(super) fn valid_label(value: &str, max_chars: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
}

pub(super) fn valid_isrc(value: &str) -> bool {
    let bytes = value.as_bytes();
    bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5]
            .iter()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit())
        && bytes[5..].iter().all(u8::is_ascii_digit)
}

pub(super) async fn propose_recording(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    input: Result<Json<MetadataProposal>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(proposal) = input.map_err(|_| AuthFailure::Validation)?;
    if !proposal.is_valid() {
        return Err(AuthFailure::Validation);
    }
    let digest =
        Sha256::digest(serde_json::to_vec(&proposal).map_err(|_| AuthFailure::Unavailable)?);

    let hint =
        if let (Some(discovery_id), Some(source)) = (&proposal.discovery_id, &proposal.source) {
            super::recommendation_hints::fetch(
                &catalog,
                &headers,
                source,
                discovery_id,
                &proposal.title,
                proposal.duration_ms,
            )
            .await?
        } else {
            None
        };
    let mut transaction = catalog.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM recording_receipts WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some((saved_digest, response)) = receipt {
        if saved_digest != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        let body = serde_json::from_str(&response).map_err(|_| AuthFailure::Unavailable)?;
        transaction.commit().await?;
        return Ok(created(body));
    }

    let existing = match &proposal.source {
        Some(source) => source.find(&mut transaction).await?,
        None => None,
    };
    let (id, mut body) = if let Some(target) = proposal.target_recording_id {
        let track = resolve_track(&mut transaction, &target.to_string())
            .await?
            .ok_or(AuthFailure::TrackNotFound)?;
        let id = track.id.to_string();
        let source = proposal.source.as_ref().ok_or(AuthFailure::Validation)?;
        if let Some(existing) = existing {
            let other = resolve_track(&mut transaction, &existing)
                .await?
                .ok_or(AuthFailure::Unavailable)?;
            if other.id != track.id {
                return Err(AuthFailure::Conflict);
            }
        } else {
            // A client has matched a playable provider item to the existing
            // canonical metadata. Never merge unrelated provider identities.
            if search_key(&track.title) != search_key(&proposal.title)
                || track.artists.is_empty()
                || !matches!(
                    track.version_kind.as_str(),
                    "unknown" | "master" | "original"
                )
                || !track.duration_ms.zip(proposal.duration_ms).is_some_and(
                    |(expected, observed)| expected > 0 && expected.abs_diff(observed) <= 5000,
                )
            {
                return Err(AuthFailure::Validation);
            }
            source.insert(&mut transaction, &id).await?;
        }
        source.mark_playable(&mut transaction).await?;
        (
            id,
            serde_json::to_value(track).map_err(|_| AuthFailure::Unavailable)?,
        )
    } else if let Some(id) = existing {
        // The same provider item is a stable identity, not a title-based match.
        // Never overwrite the first published metadata on a later proposal.
        let track = resolve_track(&mut transaction, &id)
            .await?
            .ok_or(AuthFailure::Unavailable)?;
        (
            track.id.to_string(),
            serde_json::to_value(track).map_err(|_| AuthFailure::Unavailable)?,
        )
    } else {
        let id = Uuid::new_v4().to_string();
        let now = now_ms().ok_or(AuthFailure::Unavailable)?;
        insert_recording(&mut transaction, &id, &proposal, now).await?;
        if let Some(source) = &proposal.source {
            source.insert(&mut transaction, &id).await?;
        }
        let mut select = QueryBuilder::new(SELECT_TRACK);
        select.push(" WHERE r.id = ").push_bind(&id);
        let row = select
            .build_query_as::<RecordingRow>()
            .fetch_one(&mut *transaction)
            .await?;
        let body =
            serde_json::to_value(Track::try_from(row)?).map_err(|_| AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO change_log (scope, kind, entity_key, version, payload, operation, created_at)
             VALUES ('catalog', 'recording', ?, 1, ?, 'upsert', ?)",
        )
        .bind(&id)
        .bind(body.to_string())
        .bind(now)
        .execute(&mut *transaction)
        .await?;
        (id, body)
    };
    if let Some(hint) = hint {
        super::recommendation_hints::store(&mut transaction, &id, hint, &account.user_id).await?;
        body = serde_json::to_value(
            resolve_track(&mut transaction, &id)
                .await?
                .ok_or(AuthFailure::Unavailable)?,
        )
        .map_err(|_| AuthFailure::Unavailable)?;
    }
    if proposal.source.is_some() && proposal.target_recording_id.is_none() {
        super::enrichment::enqueue(&mut transaction, &id).await?;
    }
    let payload = body.to_string();
    sqlx::query(
        "INSERT INTO recording_receipts (user_id, device_id, request_id, recording_id, digest, response)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(account.user_id)
    .bind(account.device_id)
    .bind(request_id)
    .bind(id)
    .bind(digest.as_slice())
    .bind(payload)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(created(body))
}

async fn insert_recording(
    database: &mut SqliteConnection,
    id: &str,
    proposal: &MetadataProposal,
    now: i64,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO recordings (id, title, sort_key, duration_ms, version_kind, added_at, revision)
         VALUES (?, ?, ?, ?, ?, ?, 1)",
    )
    .bind(id)
    .bind(&proposal.title)
    .bind(search_key(&proposal.title))
    .bind(proposal.duration_ms)
    .bind(&proposal.version_kind)
    .bind(now)
    .execute(&mut *database)
    .await?;
    for (position, name) in (1_i64..).zip(&proposal.artists) {
        // A shared name alone is insufficient to identify an artist.
        let artist_id = Uuid::new_v4().to_string();
        sqlx::query("INSERT INTO artists (id, name, sort_key, created_at) VALUES (?, ?, ?, ?)")
            .bind(&artist_id)
            .bind(name)
            .bind(search_key(name))
            .bind(now)
            .execute(&mut *database)
            .await?;
        sqlx::query("INSERT INTO recording_credits VALUES (?, ?, ?, 'credited')")
            .bind(id)
            .bind(position)
            .bind(artist_id)
            .execute(&mut *database)
            .await?;
    }

    let ids = proposal.external_ids.as_ref();
    for (field, value) in [
        ("title", Some(json!(proposal.title))),
        ("artists", Some(json!(proposal.artists))),
        ("version_kind", Some(json!(proposal.version_kind))),
        (
            "duration_ms",
            proposal.duration_ms.map(|value| json!(value)),
        ),
        (
            "isrc",
            ids.and_then(|ids| ids.isrc.as_ref())
                .map(|value| json!(value)),
        ),
        (
            "mbid",
            ids.and_then(|ids| ids.mbid).map(|value| json!(value)),
        ),
    ] {
        if let Some(value) = value {
            sqlx::query(
                "INSERT INTO metadata_evidence (id, kind, entity_id, field, value, origin, confidence, observed_at)
                 VALUES (?, 'recording', ?, ?, ?, ?, 0, ?)",
            )
            .bind(Uuid::new_v4().to_string())
            .bind(id)
            .bind(field)
            .bind(value.to_string())
            .bind(proposal.provenance.as_str())
            .bind(now)
            .execute(&mut *database)
            .await?;
        }
    }
    Ok(())
}

fn created(body: Value) -> Response {
    (
        StatusCode::CREATED,
        [(header::CACHE_CONTROL, "no-store")],
        Json(body),
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_observation_never_invents_credits_or_identity() {
        let body = json!({
            "title": "Unidentified track",
            "artists": [],
            "version_kind": "unknown",
            "provenance": "provider_observation",
            "source": {"provider": "youtube", "external_key": "abcdefghijk"}
        });
        let valid = |value| {
            serde_json::from_value::<MetadataProposal>(value)
                .unwrap()
                .is_valid()
        };
        assert!(valid(body.clone()));
        for (field, value) in [
            ("artists", json!(["Uploader"])),
            ("version_kind", json!("original")),
            ("source", Value::Null),
            ("external_ids", json!({"mbid": Uuid::new_v4()})),
            ("provenance", json!("manual")),
        ] {
            let mut invalid = body.clone();
            invalid[field] = value;
            assert!(!valid(invalid));
        }
    }
}

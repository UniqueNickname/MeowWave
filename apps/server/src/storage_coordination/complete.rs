//! Successful publication is transactional and bound to the current lease.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::Response,
    routing::post,
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sha2::{Digest, Sha256};
use sqlx::{Sqlite, Transaction};
use uuid::Uuid;

use super::{nodes::authenticate_node, StorageState};
use crate::auth::{local_peer, now_ms, AuthFailure};
use crate::operations::respond;

pub(super) mod local_artwork;

use local_artwork::Media;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/jobs/describe", post(describe))
        .route("/v1/storage/jobs/complete", post(complete))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Lease {
    generation: i64,
    policy_revision: i64,
    pub(super) job_id: String,
    pub(super) fence: i64,
}

#[derive(sqlx::FromRow)]
struct Target {
    recording_id: Option<String>,
    release_id: Option<String>,
    kind: String,
    title: Option<String>,
    duration_ms: Option<i64>,
    client_fallback: bool,
    release_mbid: Option<String>,
    release_group_mbid: Option<String>,
}

async fn target(
    tx: &mut Transaction<'_, Sqlite>,
    lease: &Lease,
    node: &str,
    now: i64,
) -> Result<Target, AuthFailure> {
    sqlx::query_as(
        "SELECT j.recording_id, j.release_id, j.kind, r.title, r.duration_ms,
                coalesce(j.error_code='SOURCE_UNAVAILABLE',0) AS client_fallback,
                (SELECT external_id FROM catalog_external_ids
                 WHERE release_id = j.release_id AND provider = 'musicbrainz') AS release_mbid,
                (SELECT e.external_id FROM catalog_external_ids e JOIN releases rel
                   ON rel.group_id = e.release_group_id
                 WHERE rel.id = j.release_id AND e.provider = 'musicbrainz') AS release_group_mbid
         FROM storage_jobs j
         LEFT JOIN recordings r ON r.id = j.recording_id
         JOIN storage_nodes n ON n.id = j.node_id
         CROSS JOIN storage_policy p
         WHERE j.id = ?1 AND j.fence = ?2 AND j.node_id = ?3
           AND j.lease_generation = ?4 AND j.lease_until > ?5
           AND j.status = 'running' AND p.revision = ?6
           AND n.last_heartbeat > ?7
           AND (p.auto_fill_enabled = 1 OR EXISTS (
               SELECT 1 FROM storage_batches b WHERE b.id = j.batch_id
               AND b.cancelled_at IS NULL
           )) AND (r.id IS NULL OR r.merged_to IS NULL)",
    )
    .bind(&lease.job_id)
    .bind(lease.fence)
    .bind(node)
    .bind(lease.generation)
    .bind(now)
    .bind(lease.policy_revision)
    .bind(now - 60_000)
    .fetch_optional(&mut **tx)
    .await?
    .ok_or(AuthFailure::SyncConflict)
}

#[derive(Serialize, sqlx::FromRow)]
struct Placement {
    artist: Option<String>,
    album: Option<String>,
    release_date: Option<String>,
    disc: Option<i64>,
    track: Option<i64>,
    artwork_url: Option<String>,
    artist_artwork_url: Option<String>,
}

async fn placement(
    tx: &mut Transaction<'_, Sqlite>,
    recording: Option<&str>,
    release: Option<&str>,
) -> Result<Placement, AuthFailure> {
    Ok(sqlx::query_as(
        "WITH chosen AS (
           SELECT rel.id, rel.title, rel.release_date, t.disc, t.position
           FROM releases rel JOIN release_groups g ON g.id = rel.group_id
           LEFT JOIN release_tracks t ON t.release_id = rel.id AND t.recording_id = ?1
           WHERE rel.id = ?2 OR (?2 IS NULL AND t.recording_id = ?1)
           ORDER BY CASE g.type WHEN 'album' THEN 0 WHEN 'ep' THEN 1 WHEN 'single' THEN 2 ELSE 3 END,
                    rel.release_date IS NULL, rel.release_date, rel.id, t.disc, t.position LIMIT 1
         ), linked(id) AS (
           SELECT ?1 UNION SELECT recording_id FROM release_tracks WHERE release_id=?2
           UNION SELECT r.id FROM recordings r JOIN linked ON r.merged_to = linked.id
         ), observed AS (
           SELECT o.placement FROM storage_source_observations o
           JOIN recording_sources s ON s.id = o.source_id JOIN linked ON linked.id = s.recording_id
           WHERE o.placement IS NOT NULL AND (?2 IS NULL OR EXISTS (
             SELECT 1 FROM chosen c WHERE c.title=json_extract(o.placement,'$.album')
           ))
           ORDER BY (json_extract(o.placement,'$.artist') IS NULL),
                    (json_extract(o.placement,'$.album') IS NULL), o.observed_at DESC, s.id LIMIT 1
         ), resolved AS (SELECT coalesce(
           (SELECT a.name FROM chosen x JOIN release_credits c ON c.release_id=x.id
              JOIN artists a ON a.id=c.artist_id ORDER BY c.position LIMIT 1),
           (SELECT a.name FROM recording_credits c JOIN artists a ON a.id=c.artist_id
              WHERE c.recording_id=coalesce(?1,(SELECT recording_id FROM release_tracks
                 WHERE release_id=?2 ORDER BY disc,position LIMIT 1))
              ORDER BY c.position LIMIT 1),
           (SELECT json_extract(placement,'$.artist') FROM observed)
         ) AS artist,
         coalesce((SELECT title FROM chosen),
                  (SELECT json_extract(placement,'$.album') FROM observed)) AS album,
         coalesce((SELECT release_date FROM chosen),
                  (SELECT json_extract(placement,'$.release_date') FROM observed)) AS release_date,
         coalesce((SELECT disc FROM chosen),
                  (SELECT json_extract(placement,'$.disc') FROM observed)) AS disc,
         coalesce((SELECT position FROM chosen),
                  (SELECT json_extract(placement,'$.track') FROM observed)) AS track)
         SELECT resolved.*,
           (SELECT json_extract(placement,'$.artwork_url') FROM observed
             WHERE json_extract(placement,'$.album') = resolved.album
               AND json_extract(placement,'$.artist') = resolved.artist) AS artwork_url,
           (SELECT json_extract(placement,'$.artist_artwork_url') FROM observed
             WHERE json_extract(placement,'$.artist') = resolved.artist) AS artist_artwork_url
         FROM resolved",
    )
    .bind(recording)
    .bind(release)
    .fetch_one(&mut **tx)
    .await?)
}

#[derive(Serialize, sqlx::FromRow)]
struct Source {
    id: String,
    provider: String,
    external_key: String,
    observed_duration_ms: Option<i64>,
}

async fn describe(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Lease>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(lease) = input.map_err(|_| AuthFailure::Validation)?;
    let mut tx = state.database.begin().await?;
    let node = authenticate_node(&mut tx, &headers, lease.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let target = target(&mut tx, &lease, &node, now).await?;
    let sources: Vec<Source> = sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
             SELECT ?1 UNION SELECT r.id FROM recordings r JOIN linked ON r.merged_to = linked.id
         )
         SELECT s.id, s.provider, s.external_key, o.duration_ms AS observed_duration_ms
         FROM recording_sources s JOIN linked ON linked.id = s.recording_id
         LEFT JOIN storage_source_observations o ON o.source_id = s.id
         ORDER BY o.observed_at IS NULL, o.observed_at DESC, s.id LIMIT 32",
    )
    .bind(&target.recording_id)
    .fetch_all(&mut *tx)
    .await?;
    let placement = placement(
        &mut tx,
        target.recording_id.as_deref(),
        target.release_id.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "placement": placement,
            "kind": target.kind,
            "recording_id": target.recording_id,
            "release_id": target.release_id,
            "duration_ms": target.duration_ms,
            "title": target.title,
            "release_mbid": target.release_mbid,
            "release_group_mbid": target.release_group_mbid,
            "sources": sources,
        })),
    ))
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Complete {
    lease: Lease,
    digest: String,
    size_bytes: i64,
    provenance: String,
    media: Media,
}

impl Complete {
    fn valid(&self) -> bool {
        self.digest.len() == 64
            && self
                .digest
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && self.size_bytes > 0
            && (1..=512).contains(&self.provenance.len())
            && !self.provenance.chars().any(char::is_control)
            && match &self.media {
                Media::Audio {
                    container,
                    codec,
                    bitrate,
                    sample_rate,
                    duration_ms,
                    ..
                } => {
                    super::media::supported(container, codec)
                        && (1..=20_000_000).contains(bitrate)
                        && (8_000..=384_000).contains(sample_rate)
                        && (1..=1_205_000).contains(duration_ms)
                }
                Media::Artwork {
                    mime_type,
                    width,
                    height,
                } => {
                    matches!(
                        mime_type.as_str(),
                        "image/jpeg" | "image/png" | "image/webp"
                    ) && (1..=4096).contains(width)
                        && (1..=4096).contains(height)
                        && self.size_bytes <= 8 * 1024 * 1024
                }
            }
    }
}
async fn save_asset(
    tx: &mut Transaction<'_, Sqlite>,
    input: &Complete,
    target: &Target,
) -> Result<String, AuthFailure> {
    local_artwork::validate(tx, input, target).await?;
    let id = Uuid::new_v4().to_string();
    match &input.media {
        Media::Audio {
            source_id,
            container,
            codec,
            bitrate,
            sample_rate,
            duration_ms,
        } => {
            let recording = target
                .recording_id
                .as_ref()
                .ok_or(AuthFailure::Validation)?;
            if !matches!(target.kind.as_str(), "resolve" | "audio") {
                return Err(AuthFailure::Validation);
            }
            let expected = if source_id.is_none() {
                if input.provenance != super::fallback::PROVENANCE {
                    return Err(AuthFailure::Validation);
                }
                super::client_priority::expected(
                    tx,
                    &input.lease.job_id,
                    input.lease.fence,
                    &input.digest,
                    input.size_bytes,
                )
                .await?
            } else {
                target.duration_ms
            };
            if !super::fallback::valid_audio_source(
                tx,
                recording,
                source_id.as_deref(),
                expected,
                *duration_ms,
                target.client_fallback,
            )
            .await?
            {
                return Err(AuthFailure::Validation);
            }
            let provenance = super::provenance::publication(
                tx,
                source_id.as_deref(),
                &input.lease,
                &input.digest,
                input.size_bytes,
            )
            .await?;
            let id: String = sqlx::query_scalar(
                "INSERT INTO audio_assets
                 (id, recording_id, originating_source_id, sha256, size_bytes, container,
                  codec, bitrate, sample_rate, duration_ms, verification_state, provenance)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, 'verified', ?)
                 ON CONFLICT(recording_id, sha256) DO UPDATE SET verification_state = 'verified'
                 WHERE audio_assets.size_bytes = excluded.size_bytes
                   AND audio_assets.container = excluded.container AND audio_assets.codec = excluded.codec
                   AND audio_assets.duration_ms = excluded.duration_ms
                 RETURNING id",
            )
            .bind(id)
            .bind(recording)
            .bind(source_id)
            .bind(&input.digest)
            .bind(input.size_bytes)
            .bind(container)
            .bind(codec)
            .bind(bitrate)
            .bind(sample_rate)
            .bind(duration_ms)
            .bind(provenance)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AuthFailure::SyncConflict)?;
            Ok(id)
        }
        Media::Artwork {
            mime_type,
            width,
            height,
        } => {
            let release = target.release_id.as_ref().ok_or(AuthFailure::Validation)?;
            if target.kind != "artwork" {
                return Err(AuthFailure::Validation);
            }
            let existing: Option<String> = sqlx::query_scalar(
                "SELECT id FROM artwork_assets WHERE release_id = ? AND sha256 = ?
                 AND variant = 'original' AND size_bytes = ? AND mime_type = ?
                 AND width = ? AND height = ? LIMIT 1",
            )
            .bind(release)
            .bind(&input.digest)
            .bind(input.size_bytes)
            .bind(mime_type)
            .bind(width)
            .bind(height)
            .fetch_optional(&mut **tx)
            .await?;
            if let Some(existing) = existing {
                return Ok(existing);
            }
            sqlx::query(
                "INSERT INTO artwork_assets
                 (id, release_id, provenance, sha256, size_bytes, mime_type, width, height, variant, revision)
                 VALUES (?, ?, ?, ?, ?, ?, ?, ?, 'original',
                 (SELECT coalesce(max(revision), 0) + 1 FROM artwork_assets WHERE release_id = ?))",
            )
            .bind(&id)
            .bind(release)
            .bind(&input.provenance)
            .bind(&input.digest)
            .bind(input.size_bytes)
            .bind(mime_type)
            .bind(width)
            .bind(height)
            .bind(release)
            .execute(&mut **tx)
            .await?;
            Ok(id)
        }
    }
}

async fn complete(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Complete>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !input.valid() {
        return Err(AuthFailure::Validation);
    }
    let lease = &input.lease;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let node = authenticate_node(&mut tx, &headers, lease.generation).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let payload = serde_json::to_vec(&input).map_err(|_| AuthFailure::Validation)?;
    let hash = Sha256::digest(payload).to_vec();
    let previous: Option<(String, i64, Vec<u8>, String)> = sqlx::query_as(
        "SELECT node_id, generation, payload_hash, asset_id FROM storage_job_completions
         WHERE job_id = ? AND fence = ?",
    )
    .bind(&lease.job_id)
    .bind(lease.fence)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((previous_node, generation, previous_hash, asset)) = previous {
        if previous_node != node || generation != lease.generation || previous_hash != hash {
            return Err(AuthFailure::SyncConflict);
        }
        return Ok(respond(StatusCode::OK, Some(json!({"asset_id": asset}))));
    }
    let deleting: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM storage_deletions WHERE node_id = ?
         AND completed_at IS NULL)",
    )
    .bind(&node)
    .fetch_one(&mut *tx)
    .await?;
    if deleting {
        return Err(AuthFailure::SyncConflict);
    }
    let target = target(&mut tx, lease, &node, now).await?;
    let asset = save_asset(&mut tx, &input, &target).await?;
    let (kind, link_sql) = match input.media {
        Media::Audio { .. } => (
            "audio",
            "INSERT INTO storage_audio_objects VALUES (?, ?, ?)
             ON CONFLICT(asset_id, node_id) DO UPDATE SET object_key = excluded.object_key",
        ),
        Media::Artwork { .. } => (
            "artwork",
            "INSERT INTO storage_artwork_objects VALUES (?, ?, ?)
             ON CONFLICT(asset_id, node_id) DO UPDATE SET object_key = excluded.object_key",
        ),
    };
    let changed = sqlx::query(
        "INSERT INTO storage_objects (node_id, object_key, size_bytes, generation, status, verified_at)
         VALUES (?, ?, ?, ?, 'ready', ?)
         ON CONFLICT(node_id, object_key) DO UPDATE SET generation = excluded.generation,
             status = 'ready', verified_at = excluded.verified_at
         WHERE storage_objects.size_bytes = excluded.size_bytes",
    )
    .bind(&node)
    .bind(&input.digest)
    .bind(input.size_bytes)
    .bind(lease.generation)
    .bind(now)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if changed != 1 {
        return Err(AuthFailure::SyncConflict);
    }
    sqlx::query(link_sql)
        .bind(&asset)
        .bind(&node)
        .bind(&input.digest)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO storage_asset_permissions VALUES (?, ?, ?, ?)
         ON CONFLICT(asset_id) DO NOTHING",
    )
    .bind(&asset)
    .bind(kind)
    .bind(&input.provenance)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query("INSERT INTO storage_job_completions VALUES (?, ?, ?, ?, ?, ?)")
        .bind(&lease.job_id)
        .bind(lease.fence)
        .bind(node)
        .bind(lease.generation)
        .bind(hash)
        .bind(&asset)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE storage_jobs SET status = 'completed', node_id = NULL,
         lease_until = NULL, lease_generation = NULL, error_code = NULL WHERE id = ?",
    )
    .bind(&lease.job_id)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"asset_id": asset}))))
}

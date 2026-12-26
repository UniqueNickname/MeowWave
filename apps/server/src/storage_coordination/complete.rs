//! Successful publication is transactional and bound to the current lease.
use std::{net::SocketAddr, sync::Arc};

use axum::{
    extract::{rejection::JsonRejection, ConnectInfo, DefaultBodyLimit, State},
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

mod discover;
pub(super) mod local_artwork;
mod placement;
mod progress;
mod publish;
mod search_identity;
mod source_preferences;
use placement::placement;
use search_identity::search_identity;

use local_artwork::Media;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/jobs/describe", post(describe))
        .route(
            "/v1/storage/jobs/register-source",
            post(discover::register).layer(DefaultBodyLimit::max(16 * 1024)),
        )
        .route("/v1/storage/jobs/complete", post(complete))
        .route(
            "/v1/storage/jobs/progress",
            post(progress::record).layer(DefaultBodyLimit::max(4096)),
        )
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
    quality_profile: String,
    title: Option<String>,
    duration_ms: Option<i64>,
    client_fallback: bool,
    manual_youtube_id: Option<String>,
    manual_ignore_duration: bool,
    source_preferences: Option<String>,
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
        "SELECT j.recording_id, j.release_id, j.kind, j.quality_profile, r.title, r.duration_ms,
                coalesce(j.error_code='SOURCE_UNAVAILABLE',0) AS client_fallback,
                j.manual_youtube_id,j.manual_ignore_duration,j.source_preferences,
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
           AND (j.recording_id IS NULL OR (j.quality_profile='playback' AND EXISTS (SELECT 1 FROM storage_online_requests p2 JOIN devices d ON d.id=p2.device_id JOIN users u ON u.id=d.user_id WHERE p2.recording_id=j.recording_id AND p2.last_seen>?7 AND d.revoked_at IS NULL AND u.status='active')) OR (j.quality_profile<>'playback' AND EXISTS (
               SELECT 1 FROM storage_authorized_audio a WHERE a.recording_id=j.recording_id)))
           AND n.last_heartbeat > ?7
           AND (p.auto_fill_enabled = 1 OR j.quality_profile='playback' OR EXISTS (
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
    let source_filter = source_preferences::descriptor_filter(&mut tx, &target).await?;
    let sources: Vec<Source> = sqlx::query_as(
        "WITH RECURSIVE linked(id) AS (
             SELECT ?1 UNION SELECT r.id FROM recordings r JOIN linked ON r.merged_to = linked.id
         )
         SELECT s.id, s.provider, s.external_key, o.duration_ms AS observed_duration_ms
         FROM recording_sources s JOIN linked ON linked.id = s.recording_id
         LEFT JOIN storage_source_observations o ON o.source_id = s.id
         WHERE s.provider NOT IN ('khinsider','soulseek')
         AND (?2 IS NULL OR (s.provider='youtube' AND s.external_key=?2))
         AND (?3 IS NULL OR EXISTS (SELECT 1 FROM json_each(?3) pref WHERE pref.value=s.provider))
         ORDER BY (SELECT key FROM json_each(?3) pref WHERE pref.value=s.provider), o.observed_at IS NULL, o.observed_at DESC, s.id LIMIT 32",
    )
    .bind(&target.recording_id)
    .bind(&target.manual_youtube_id)
    .bind(source_filter)
    .fetch_all(&mut *tx)
    .await?;
    let placement = placement(
        &mut tx,
        target.recording_id.as_deref(),
        target.release_id.as_deref(),
    )
    .await?;
    let identity = search_identity(&mut tx, target.recording_id.as_deref()).await?;
    let baseline = super::quality_upgrade::baseline_for(
        &mut tx,
        target.recording_id.as_deref(),
        &target.quality_profile,
    )
    .await?;
    let cache_policy = if target.quality_profile == "playback" {
        Some(super::online_cache::policy(&mut tx).await?)
    } else {
        None
    };
    let cache_candidate = if target.quality_profile == "original"
        && target.manual_youtube_id.is_none()
    {
        super::online_cache::promotion(&mut tx, target.recording_id.as_deref(), &node, now).await?
    } else {
        None
    };
    let source_preferences = source_preferences::read(&target)?;
    tx.commit().await?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({
            "source_preferences": source_preferences,
            "cache_policy": cache_policy,
            "cache_candidate": cache_candidate,
            "placement": placement,
            "search_artist": identity.artist,
            "search_artist_aliases": identity.aliases,
            "quality_baseline": baseline,
            "manual_youtube_id": target.manual_youtube_id,
            "manual_ignore_duration": target.manual_ignore_duration,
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
                    stream_bitrate,
                    sample_rate,
                    bit_depth,
                    duration_ms,
                    ..
                } => {
                    super::media::supported(container, codec)
                        && (1..=20_000_000).contains(bitrate)
                        && stream_bitrate.is_none_or(|measured| measured == *bitrate)
                        && (8_000..=384_000).contains(sample_rate)
                        && bit_depth.is_none_or(|depth| (1..=64).contains(&depth))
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
            stream_bitrate,
            sample_rate,
            bit_depth,
            duration_ms,
        } => {
            let recording = target
                .recording_id
                .as_ref()
                .ok_or(AuthFailure::Validation)?;
            if !matches!(target.kind.as_str(), "resolve" | "audio") {
                return Err(AuthFailure::Validation);
            }
            source_preferences::validate_publication(tx, target, input, source_id.as_deref())
                .await?;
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
            } else if let Some(selected) = target.manual_youtube_id.as_deref() {
                let observed: Option<i64> = sqlx::query_scalar(
                    "SELECT o.duration_ms FROM recording_sources s JOIN storage_source_observations o ON o.source_id=s.id
                     WHERE s.id=? AND s.provider='youtube' AND s.external_key=?",
                )
                .bind(source_id.as_deref()).bind(selected).fetch_optional(&mut **tx).await?;
                let observed = observed.ok_or(AuthFailure::Validation)?;
                if target.manual_ignore_duration {
                    Some(observed)
                } else {
                    target.duration_ms.or(Some(observed))
                }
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
            let mut provenance = super::provenance::publication(
                tx,
                source_id.as_deref(),
                &input.lease,
                &input.digest,
                input.size_bytes,
                target.manual_youtube_id.is_some(),
            )
            .await?;
            if bit_depth.is_some() {
                provenance.add_measurement(
                    meowwave_native_music::audio_provenance::MeasuredAudio {
                        container: container.clone(),
                        codec: codec.clone(),
                        bitrate: Some(*bitrate),
                        sample_rate: Some(*sample_rate),
                        bit_depth: *bit_depth,
                    },
                )?;
            }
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
            .bind(&provenance.metadata)
            .fetch_optional(&mut **tx)
            .await?
            .ok_or(AuthFailure::SyncConflict)?;
            if let Some(bitrate) = stream_bitrate {
                super::quality_measurements::record(tx, &id, *bitrate).await?;
            }
            provenance.save_label(tx, &id).await?;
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
    let builtin: bool = sqlx::query_scalar("SELECT role='builtin' FROM storage_nodes WHERE id=?")
        .bind(&node)
        .fetch_one(&mut *tx)
        .await?;
    if !builtin {
        return Err(AuthFailure::Forbidden);
    }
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
    super::quality_upgrade::validate_publication(
        &mut tx,
        target.recording_id.as_deref(),
        &target.quality_profile,
        &input.digest,
        input.media.quality(),
    )
    .await?;
    let asset = if target.quality_profile == super::online_cache::PROFILE {
        publish::cache(&mut tx, &input, &target, &node, now).await?
    } else {
        publish::permanent(&mut tx, &input, &target, &node, now).await?
    };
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
         lease_until = NULL, lease_generation = NULL, error_code = NULL, waiting_for_source=0, next_attempt_at=0 WHERE id = ?",
    )
    .bind(&lease.job_id)
    .execute(&mut *tx)
    .await?;
    super::plan::finish_available_audio(&mut tx).await?;
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"asset_id": asset}))))
}

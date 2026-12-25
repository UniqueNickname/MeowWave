//! Signed direct upload of an existing local lyric manifest. Central API
//! handles only identity, query metadata and authorization.
use super::*;
use serde::Serialize;
use sha2::{Digest, Sha256};

const TTL: i64 = 60_000;

pub(super) fn router() -> Router<Arc<StorageState>> {
    Router::new()
        .route("/v1/storage/lyrics/upload-next", post(next))
        .route("/v1/storage/lyrics/upload-authorize", post(authorize))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Input {
    after: String,
    unavailable_ticket: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Authorize {
    generation: i64,
    ticket: String,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Claims {
    scope: String,
    node_id: String,
    generation: i64,
    asset_id: String,
    query_hash: String,
    user_id: String,
    device_id: String,
    session_id: String,
    expires_at_ms: i64,
}

#[derive(sqlx::FromRow, Serialize)]
struct Candidate {
    asset_id: String,
    recording_id: String,
    audio_digest: String,
    query: String,
    node_id: String,
    generation: i64,
    endpoint: String,
}

const CANDIDATES: &str = "
    WITH RECURSIVE available(id) AS (
        SELECT recording_id FROM device_availability
        WHERE user_id=?1 AND device_id=?2 AND state='available'
        UNION SELECT r.merged_to FROM recordings r JOIN available a ON a.id=r.id
        WHERE r.merged_to IS NOT NULL
    )
    SELECT c.asset_id,c.recording_id,c.audio_digest,c.query,c.node_id,c.generation,c.endpoint
    FROM storage_lyrics_candidates c JOIN available a ON a.id=c.recording_id
    JOIN storage_nodes n ON n.id=c.node_id
    LEFT JOIN storage_lyrics l ON l.node_id=c.node_id AND l.asset_id=c.asset_id
    WHERE n.role='builtin' AND n.forgotten=0 AND c.last_heartbeat>?3-60000 AND length(c.query)<=4096
      AND (l.asset_id IS NULL OR l.generation<>c.generation OR l.query<>c.query OR l.status<>'ready')
      AND NOT EXISTS (SELECT 1 FROM storage_deletions d WHERE d.node_id=c.node_id
                      AND d.object_key=c.audio_digest AND d.completed_at IS NULL)
      AND NOT EXISTS (SELECT 1 FROM storage_lyrics_upload_skips s
          WHERE s.device_id=?2 AND s.node_id=c.node_id AND s.asset_id=c.asset_id AND s.until_ms>?3)
      AND (CASE WHEN ?4 IS NULL THEN c.asset_id||':'||c.node_id>?5
           ELSE c.asset_id=?4 AND c.node_id=?5 END)
    ORDER BY c.asset_id,c.node_id LIMIT 1";

fn query_hash(query: &str) -> String {
    use std::fmt::Write as _;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(query.as_bytes()) {
        let _ = write!(&mut digest, "{byte:02x}");
    }
    digest
}

fn claims(state: &StorageState, ticket: &str, now: i64) -> Result<Claims, AuthFailure> {
    if ticket.len() > 4096 {
        return Err(AuthFailure::Validation);
    }
    let bytes = state
        .grant
        .verify_storage(ticket)
        .ok_or(AuthFailure::Forbidden)?;
    let value: Claims = serde_json::from_slice(&bytes).map_err(|_| AuthFailure::Forbidden)?;
    if value.scope != "lyrics:upload"
        || value.expires_at_ms <= now
        || value.expires_at_ms > now + TTL
    {
        return Err(AuthFailure::Forbidden);
    }
    Ok(value)
}

async fn next(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Input>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if input.after.len() > 128
        || input
            .unavailable_ticket
            .as_ref()
            .is_some_and(|s| s.len() > 4096)
    {
        return Err(AuthFailure::Validation);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut tx = state.database.begin_with("BEGIN IMMEDIATE").await?;
    let session = crate::auth::authenticate(&mut *tx, &headers, now).await?;
    if session.user.status != "active" {
        return Err(AuthFailure::Forbidden);
    }
    if !enabled() {
        return Ok(respond(StatusCode::OK, Some(json!({"grant":null}))));
    }
    sqlx::query(
        "INSERT INTO storage_lyrics_upload_presence VALUES (?,?)
                 ON CONFLICT(device_id) DO UPDATE SET last_seen=excluded.last_seen",
    )
    .bind(&session.device_id)
    .bind(now)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM storage_lyrics_upload_skips WHERE until_ms<=?")
        .bind(now)
        .execute(&mut *tx)
        .await?;
    if let Some(value) = input
        .unavailable_ticket
        .as_deref()
        .and_then(|ticket| claims(&state, ticket, now).ok())
        .filter(|value| {
            value.user_id == session.user.id
                && value.device_id == session.device_id
                && value.session_id == session.session_id
        })
    {
        sqlx::query(
            "INSERT INTO storage_lyrics_upload_skips (device_id,node_id,asset_id,until_ms)
             SELECT ?1,node_id,asset_id,?4 FROM storage_audio_objects
             WHERE node_id=?2 AND asset_id=?3
             ON CONFLICT(device_id,node_id,asset_id) DO UPDATE SET until_ms=excluded.until_ms",
        )
        .bind(&session.device_id)
        .bind(&value.node_id)
        .bind(&value.asset_id)
        .bind(now + 600_000)
        .execute(&mut *tx)
        .await?;
    }
    let candidate: Option<Candidate> = sqlx::query_as(CANDIDATES)
        .bind(&session.user.id)
        .bind(&session.device_id)
        .bind(now)
        .bind(None::<String>)
        .bind(&input.after)
        .fetch_optional(&mut *tx)
        .await?;
    tx.commit().await?;
    let Some(candidate) = candidate else {
        return Ok(respond(StatusCode::OK, Some(json!({"grant":null}))));
    };
    let value = Claims {
        scope: "lyrics:upload".into(),
        node_id: candidate.node_id.clone(),
        generation: candidate.generation,
        asset_id: candidate.asset_id.clone(),
        query_hash: query_hash(&candidate.query),
        user_id: session.user.id,
        device_id: session.device_id,
        session_id: session.session_id,
        expires_at_ms: now + TTL,
    };
    let bytes = serde_json::to_vec(&value).map_err(|_| AuthFailure::Unavailable)?;
    Ok(respond(
        StatusCode::OK,
        Some(json!({"grant":{
            "target":candidate,
            "ticket":state.grant.sign_storage(&bytes)
        }})),
    ))
}

async fn authorize(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<Arc<StorageState>>,
    headers: HeaderMap,
    input: Result<Json<Authorize>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    if !enabled() {
        return Err(AuthFailure::Forbidden);
    }
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let value = claims(&state, &input.ticket, now)?;
    let mut tx = state.database.begin().await?;
    let node = authenticate_node(&mut tx, &headers, input.generation).await?;
    if value.node_id != node || value.generation != input.generation {
        return Err(AuthFailure::Forbidden);
    }
    let active: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM sessions s JOIN users u ON u.id=s.user_id
         JOIN devices d ON d.id=s.device_id AND d.user_id=s.user_id
         WHERE s.id=? AND s.user_id=? AND s.device_id=? AND s.revoked_at IS NULL
           AND s.expires_at>? AND s.access_expires_at>? AND d.revoked_at IS NULL AND u.status='active')",
    )
    .bind(&value.session_id)
    .bind(&value.user_id)
    .bind(&value.device_id)
    .bind(now)
    .bind(now)
    .fetch_one(&mut *tx)
    .await?;
    if !active {
        return Err(AuthFailure::Forbidden);
    }
    let candidate: Candidate = sqlx::query_as(CANDIDATES)
        .bind(&value.user_id)
        .bind(&value.device_id)
        .bind(now)
        .bind(&value.asset_id)
        .bind(&node)
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(AuthFailure::SyncConflict)?;
    if candidate.generation != value.generation || query_hash(&candidate.query) != value.query_hash
    {
        return Err(AuthFailure::SyncConflict);
    }
    tx.commit().await?;
    Ok(respond(StatusCode::OK, Some(json!({"target":candidate}))))
}

#[cfg(test)]
mod tests;

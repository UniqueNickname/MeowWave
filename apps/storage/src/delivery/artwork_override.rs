use super::*;
use axum::body::to_bytes;
use meowwave_native_music::artwork_upload::{
    valid_bytes, UploadGrant, BACKGROUND_MAX_SIDE, BACKGROUND_RESULT_SCOPE,
    BACKGROUND_SOURCE_SCOPE, GRANT_TTL_MS, SCOPE,
};
use sha2::{Digest, Sha256};
use std::{io::Write as _, time::Duration};

fn verify_upload(ticket: &str, credentials: &Credentials) -> Option<UploadGrant> {
    if ticket.len() > 4096 {
        return None;
    }
    let (message, signature) = ticket.rsplit_once('.')?;
    let encoded = message.strip_prefix("mw-storage-v1.")?;
    let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).ok()?).ok()?;
    public_key(&credentials.read_public_key)?
        .verify_strict(message.as_bytes(), &signature)
        .ok()?;
    let grant: UploadGrant = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()?;
    (matches!(
        grant.scope.as_str(),
        SCOPE | BACKGROUND_SOURCE_SCOPE | BACKGROUND_RESULT_SCOPE
    ) && grant.node_id == credentials.node_id
        && grant.generation == credentials.generation
        && grant.expires_at_ms > now
        && grant.expires_at_ms <= now + GRANT_TTL_MS
        && valid_bytes(&grant.digest, grant.size_bytes))
    .then_some(grant)
}

async fn callback(state: &ReadState, path: &str, input: &serde_json::Value) -> StatusCode {
    let Ok(url) = server_origin(&state.credentials.server)
        .and_then(|origin| origin.join(path).map_err(Into::into))
    else {
        return StatusCode::SERVICE_UNAVAILABLE;
    };
    let response = state
        .http
        .post(url)
        .bearer_auth(&state.credentials.credential)
        .json(input)
        .send()
        .await;
    response.map_or(StatusCode::SERVICE_UNAVAILABLE, |response| {
        response.status()
    })
}

async fn apply(state: &ReadState, headers: HeaderMap, body: Body, budget: u64) -> StatusCode {
    let Some(ticket) = bearer(&headers) else {
        return StatusCode::UNAUTHORIZED;
    };
    let Some(grant) = verify_upload(ticket, &state.credentials) else {
        return StatusCode::FORBIDDEN;
    };
    let length = headers
        .get(header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());
    if length != Some(grant.size_bytes) {
        return StatusCode::BAD_REQUEST;
    }
    let Ok(_permit) = state.storage.read_slots.clone().try_acquire_owned() else {
        return StatusCode::TOO_MANY_REQUESTS;
    };
    let claim = json!({"generation":grant.generation,"ticket":ticket});
    let background = grant.scope != SCOPE;
    let authorize_path = if background {
        "/v1/storage/background-artwork/authorize"
    } else {
        "/v1/storage/artwork-override/authorize"
    };
    let allowed = callback(state, authorize_path, &claim).await;
    if !allowed.is_success() {
        return allowed;
    }
    let Ok(Ok(bytes)) = tokio::time::timeout(
        Duration::from_secs(10),
        to_bytes(body, grant.size_bytes as usize),
    )
    .await
    else {
        return StatusCode::PAYLOAD_TOO_LARGE;
    };
    let mut hash = Sha256::new();
    hash.update(&bytes);
    if bytes.len() as u64 != grant.size_bytes || crate::digest_hex(hash) != grant.digest {
        return StatusCode::BAD_REQUEST;
    }
    let directory = state.storage.root.join("temporary");
    let decoded = tokio::task::spawn_blocking(move || {
        let mut file = tempfile::NamedTempFile::new_in(directory)?;
        file.write_all(&bytes)?;
        let media = crate::worker::media::artwork(file.path())?;
        Ok::<_, Box<dyn std::error::Error + Send + Sync>>((file, media))
    })
    .await;
    let Ok(Ok((file, media))) = decoded else {
        return StatusCode::UNPROCESSABLE_ENTITY;
    };
    if background
        && (media["width"]
            .as_i64()
            .is_none_or(|size| size > BACKGROUND_MAX_SIDE)
            || media["height"]
                .as_i64()
                .is_none_or(|size| size > BACKGROUND_MAX_SIDE)
            || (grant.scope == BACKGROUND_RESULT_SCOPE && media["mime_type"] != "image/webp"))
    {
        return StatusCode::UNPROCESSABLE_ENTITY;
    }
    if let Err(error) = state
        .storage
        .stage_with_budget(
            crate::Kind::Artwork,
            file.path(),
            &grant.digest,
            grant.disk_budget_bytes.min(budget),
        )
        .await
    {
        return if error.downcast_ref::<crate::Failure>() == Some(&crate::Failure::DiskFull) {
            StatusCode::INSUFFICIENT_STORAGE
        } else {
            StatusCode::SERVICE_UNAVAILABLE
        };
    }
    let complete_path = if background {
        "/v1/storage/background-artwork/complete"
    } else {
        "/v1/storage/artwork-override/complete"
    };
    callback(state, complete_path, &json!({
        "claim":claim, "mime_type":media["mime_type"], "width":media["width"], "height":media["height"]
    })).await
}

pub(super) async fn upload(
    State(state): State<Arc<ReadState>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !state.session.writes_ready() {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    }
    let Some(policy) = state.session.current() else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    no_store(
        state
            .session
            .guard(
                &policy,
                apply(&state, headers, body, policy.disk_budget_bytes),
            )
            .await
            .unwrap_or(StatusCode::CONFLICT),
    )
}

//! Background upload of existing lyrics; no network provider is used here.
use super::*;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::library::local_profile::LocalProfile;

#[derive(Default)]
pub(crate) struct Cursor {
    scope: Option<LocalScope>,
    after: String,
    unavailable_ticket: Option<Zeroizing<String>>,
}

#[derive(Deserialize)]
struct Offer {
    grant: Option<UploadGrant>,
}

#[derive(Deserialize)]
struct UploadGrant {
    ticket: String,
    target: Target,
}

#[derive(Deserialize)]
struct Target {
    asset_id: Uuid,
    recording_id: Uuid,
    node_id: String,
    endpoint: String,
    query: String,
}

pub(crate) async fn step(state: &AuthClient, cursor: &mut Cursor) -> Option<()> {
    if state.network_reauth_required() {
        return None;
    }
    let scope = {
        let mut profile = LocalProfile::open(state, None).await.ok()?;
        let has_local = sqlx::query_scalar::<_, bool>(
            "SELECT EXISTS(SELECT 1 FROM managed_audio)
                 OR EXISTS(SELECT 1 FROM text_cache WHERE provider='lrclib' AND locale='und')",
        )
        .fetch_one(&mut profile.database)
        .await
        .ok()?;
        if !has_local && cursor.unavailable_ticket.is_none() {
            return None;
        }
        profile.scope.clone()
    };
    if cursor.scope.as_ref() != Some(&scope) {
        cursor.scope = Some(scope.clone());
        cursor.after.clear();
        cursor.unavailable_ticket = None;
    }
    let offer: Offer = {
        let mut current = state.lock_session().await;
        let session = current
            .as_mut()
            .filter(|s| s.can_read_offline() && scope.matches(s))?;
        session
            .request_json(state, "v1/storage/lyrics/upload-next", 16384, |url| {
                state.http.post(url).json(&serde_json::json!({
                    "after":cursor.after,
                    "unavailable_ticket":cursor.unavailable_ticket.as_ref().map(|t|t.as_str())
                }))
            })
            .await
            .ok()?
    };
    cursor.unavailable_ticket = None;
    let Some(grant) = offer.grant else {
        cursor.after.clear();
        return None;
    };
    let ticket = Zeroizing::new(grant.ticket);
    let target = grant.target;
    cursor.after = format!("{}:{}", target.asset_id, target.node_id);
    let query: LyricsQuery = serde_json::from_str(&target.query).ok()?;
    let resolved = {
        let mut profile = LocalProfile::open(state, Some(&scope)).await.ok()?;
        crate::lyrics::upload_original(&mut profile, target.recording_id, &query).await
    };
    let Some(resolved) = resolved else {
        cursor.unavailable_ticket = Some(ticket);
        // A missing local copy is also progress through the backlog.
        return Some(());
    };
    let manifest = StoredLyrics {
        recording_id: target.recording_id.to_string(),
        asset_id: target.asset_id.to_string(),
        provider: "lrclib".into(),
        metadata: resolved.scoped_metadata(
            "lrclib",
            &target.recording_id.to_string(),
            Some(&target.asset_id.to_string()),
            query.duration_ms,
        ),
        query,
        format: resolved.text.format,
        original: resolved.original,
        checked_at: i64::try_from(
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis(),
        )
        .ok()?,
    };
    let bytes = serde_json::to_vec(&manifest).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > LIMIT || ticket.len() > 4096 {
        cursor.unavailable_ticket = Some(ticket);
        return Some(());
    }
    let endpoint = server_url(&target.endpoint).ok()?;
    if endpoint.path() != "/" {
        return None;
    }
    let url = endpoint.join("v1/objects/lyrics/fallback").ok()?;
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(15))
        .build()
        .ok()?;
    // Recheck the active account before transferring any local bytes.
    {
        let current = state.lock_session().await;
        current
            .as_ref()
            .filter(|s| s.can_read_offline() && scope.matches(s))?;
    }
    let digest = {
        use std::fmt::Write as _;
        let mut digest = String::with_capacity(64);
        for byte in Sha256::digest(&bytes) {
            let _ = write!(&mut digest, "{byte:02x}");
        }
        digest
    };
    // Retry a busy or temporarily unreachable node once before allowing
    // external acquisition. Otherwise an active client with an unreachable
    // upload endpoint could indefinitely defer the node's provider worker.
    for attempt in 0..2 {
        let response = http
            .put(url.clone())
            .bearer_auth(ticket.as_str())
            .header(header::CONTENT_TYPE, "application/json")
            .header(header::CONTENT_LENGTH, bytes.len())
            .header("x-meowwave-sha256", &digest)
            .body(bytes.clone())
            .send()
            .await;
        match response.map(|reply| reply.status()) {
            Ok(StatusCode::NO_CONTENT) => return Some(()),
            Ok(StatusCode::FORBIDDEN | StatusCode::CONFLICT) => return None,
            Ok(StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY) => break,
            _ if attempt == 0 => tokio::time::sleep(Duration::from_secs(2)).await,
            _ => break,
        }
    }
    cursor.unavailable_ticket = Some(ticket);
    Some(())
}

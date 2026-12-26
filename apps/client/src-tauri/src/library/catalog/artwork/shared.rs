//! Full-size artwork is fetched only on demand, never for every catalog row.
use crate::library::local_profile::{profile_scope, ProfileScope};
use std::time::Duration;

use base64::{engine::general_purpose::STANDARD, Engine};
use reqwest::{header, Client, StatusCode};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use uuid::Uuid;
use zeroize::Zeroizing;

use super::super::{
    super::{api::server_url, profile_db::profile_path},
    AuthClient, AuthError,
};

const LIMIT: usize = 8 * 1024 * 1024;

#[derive(Deserialize)]
struct Reply {
    grant: Option<Grant>,
}

#[derive(Deserialize)]
pub(crate) struct Grant {
    ticket: String,
    endpoint: String,
    object_key: String,
    size_bytes: usize,
    mime_type: String,
}

fn valid_image(bytes: &[u8], mime: &str) -> bool {
    match mime {
        "image/jpeg" => bytes.starts_with(&[0xff, 0xd8, 0xff]),
        "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
        "image/webp" => {
            bytes.len() >= 12
                && bytes.starts_with(b"RIFF")
                && &bytes[8..12] == b"WEBP"
                && u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]) as usize
                    == bytes.len() - 8
        }
        _ => false,
    }
}

pub(crate) async fn transfer(grant: Grant) -> Option<String> {
    if !(1..=LIMIT).contains(&grant.size_bytes)
        || grant.object_key.len() != 64
        || !grant
            .object_key
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || !matches!(
            grant.mime_type.as_str(),
            "image/jpeg" | "image/png" | "image/webp"
        )
    {
        return None;
    }
    let ticket = Zeroizing::new(grant.ticket);
    if ticket.len() > 4096 {
        return None;
    }
    let endpoint = server_url(&grant.endpoint).ok()?;
    if endpoint.path() != "/" {
        return None;
    }
    let url = endpoint
        .join(&format!("v1/objects/artwork/{}", grant.object_key))
        .ok()?;
    let http = Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let mut response = http
        .get(url)
        .bearer_auth(ticket.as_str())
        .send()
        .await
        .ok()?;
    let etag = format!("\"{}\"", grant.object_key);
    if response.status() != StatusCode::OK
        || response.content_length() != Some(grant.size_bytes as u64)
        || response.headers().get(header::ETAG)?.to_str().ok()? != etag
        || response
            .headers()
            .get(header::CONTENT_TYPE)?
            .to_str()
            .ok()?
            != grant.mime_type
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(grant.size_bytes);
    while let Some(chunk) = response.chunk().await.ok()? {
        if chunk.len() > grant.size_bytes.saturating_sub(bytes.len()) {
            return None;
        }
        bytes.extend_from_slice(&chunk);
    }
    if bytes.len() != grant.size_bytes || !valid_image(&bytes, &grant.mime_type) {
        return None;
    }
    let digest = Sha256::digest(&bytes);
    let expected = (0..64)
        .step_by(2)
        .map(|index| u8::from_str_radix(&grant.object_key[index..index + 2], 16).ok())
        .collect::<Option<Vec<_>>>()?;
    if digest.as_slice() != expected.as_slice() {
        return None;
    }
    Some(format!(
        "data:{};base64,{}",
        grant.mime_type,
        STANDARD.encode(bytes)
    ))
}

pub(super) async fn get(state: &AuthClient, id: Uuid) -> Result<Option<String>, AuthError> {
    let (grant, scope) = {
        let mut current = state.lock_session().await;
        let session = current
            .as_mut()
            .filter(|session| session.can_read_offline())
            .ok_or(AuthError::AuthSessionExpired)?;
        let scope = ProfileScope {
            path: profile_path(&state.data_root, &session.origin, session.user.id)?,
            device: session.device,
        };
        let reply: Result<Reply, _> = session
            .request_json(state, "v1/storage/artwork-ticket", 8192, |url| {
                state
                    .http
                    .post(url)
                    .json(&serde_json::json!({"release_id": id}))
            })
            .await;
        (reply.ok().and_then(|reply| reply.grant), scope)
    };
    let Some(grant) = grant else {
        return Ok(None);
    };
    let result = transfer(grant).await;
    if profile_scope(state).await? != scope {
        return Err(AuthError::AuthSessionExpired);
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_html_and_mismatched_image_type() {
        assert!(!valid_image(b"<html>", "image/png"));
        assert!(!valid_image(b"RIFF\x05\0\0\0WEBP", "image/webp"));
        assert!(valid_image(b"\xff\xd8\xff", "image/jpeg"));
        assert!(!valid_image(b"\xff\xd8\xff", "image/png"));
    }
}

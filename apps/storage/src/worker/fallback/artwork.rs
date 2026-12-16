//! A signed release placement can reuse a previously verified cover without
//! downloading or accepting a second client image.
use std::time::{SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::Signature;
use serde::Deserialize;

use crate::{connection::Credentials, layout::Placement, Storage};

use super::super::sources::{local_artwork, Acquired};

#[derive(Deserialize)]
struct Claims {
    scope: String,
    node_id: String,
    generation: i64,
    expires_at_ms: i64,
    placement: Placement,
}

fn signed_placement(ticket: &str, credentials: &Credentials) -> Option<Placement> {
    let (message, signature) = ticket.rsplit_once('.')?;
    let encoded = message.strip_prefix("mw-storage-v1.")?;
    let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).ok()?).ok()?;
    crate::delivery::public_key(&credentials.read_public_key)?
        .verify_strict(message.as_bytes(), &signature)
        .ok()?;
    let claims: Claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(encoded).ok()?).ok()?;
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()?;
    (claims.scope == "artwork:fallback"
        && claims.node_id == credentials.node_id
        && claims.generation == credentials.generation
        && claims.expires_at_ms > now
        && claims.expires_at_ms <= now + 60_000)
        .then_some(claims.placement)
}

pub(super) async fn existing(
    storage: &Storage,
    credentials: &Credentials,
    ticket: &str,
) -> Option<Acquired> {
    let placement = signed_placement(ticket, credentials)?;
    local_artwork::existing(storage, &placement)
        .await
        .ok()
        .flatten()
}

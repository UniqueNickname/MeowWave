use std::time::{SystemTime, UNIX_EPOCH};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_GRANT_BYTES: usize = 4096;
const MAX_LIFETIME: u64 = 30 * 24 * 60 * 60;

#[cfg_attr(windows, derive(serde::Serialize, Deserialize))]
pub(super) struct OfflineAccess {
    key: [u8; 32],
    grant: Option<Zeroizing<String>>,
}

impl OfflineAccess {
    pub(super) fn from_reply(
        previous: Option<&Self>,
        grant: Option<String>,
        account: Uuid,
        device: Uuid,
    ) -> Option<Self> {
        let grant = grant.map(Zeroizing::new);
        let parsed = grant.as_deref().and_then(|token| Grant::parse(token));
        let key = previous
            .map(|access| access.key)
            .or_else(|| parsed.as_ref().map(|grant| grant.key))?;
        let valid = parsed.is_some_and(|grant| grant.verify(&key, account, device));
        if previous.is_none() && !valid {
            return None;
        }
        Some(Self {
            key,
            grant: grant.filter(|_| valid),
        })
    }

    pub(super) fn revoke(&mut self) -> bool {
        self.grant.take().is_some()
    }

    pub(super) fn allows_now(&self, account: Uuid, device: Uuid) -> bool {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .is_ok_and(|now| self.allows(account, device, now.as_secs()))
    }

    fn allows(&self, account: Uuid, device: Uuid, now: u64) -> bool {
        self.grant
            .as_deref()
            .and_then(|grant| Grant::parse(grant))
            .is_some_and(|grant| {
                (grant.claims.iat..grant.claims.exp).contains(&now)
                    && grant.verify(&self.key, account, device)
            })
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    alg: String,
    typ: String,
    jwk: Key,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Key {
    kty: String,
    crv: String,
    x: String,
}

#[derive(Deserialize)]
struct Claims {
    sub: Uuid,
    device_id: Uuid,
    iat: u64,
    exp: u64,
}

struct Grant<'a> {
    key: [u8; 32],
    claims: Claims,
    message: &'a str,
    signature: Signature,
}

impl<'a> Grant<'a> {
    fn parse(token: &'a str) -> Option<Self> {
        if token.len() > MAX_GRANT_BYTES {
            return None;
        }
        let (message, signature) = token.rsplit_once('.')?;
        let (header, claims) = message.split_once('.')?;
        let header: Header = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).ok()?).ok()?;
        if header.alg != "Ed25519"
            || header.typ != "meowwave-offline+jwt"
            || header.jwk.kty != "OKP"
            || header.jwk.crv != "Ed25519"
        {
            return None;
        }
        Some(Self {
            key: URL_SAFE_NO_PAD.decode(header.jwk.x).ok()?.try_into().ok()?,
            claims: serde_json::from_slice(&URL_SAFE_NO_PAD.decode(claims).ok()?).ok()?,
            message,
            signature: Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).ok()?).ok()?,
        })
    }

    fn verify(&self, pinned: &[u8; 32], account: Uuid, device: Uuid) -> bool {
        &self.key == pinned
            && self.claims.sub == account
            && self.claims.device_id == device
            && self
                .claims
                .exp
                .checked_sub(self.claims.iat)
                .is_some_and(|ttl| ttl <= MAX_LIFETIME)
            && VerifyingKey::from_bytes(pinned).is_ok_and(|key| {
                key.verify_strict(self.message.as_bytes(), &self.signature)
                    .is_ok()
            })
    }
}

#[cfg(test)]
pub(super) mod tests;

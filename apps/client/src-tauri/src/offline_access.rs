use std::sync::OnceLock;

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use uuid::Uuid;
use zeroize::Zeroizing;

const MAX_GRANT_BYTES: usize = 4096;
const MAX_LIFETIME: u64 = 30 * 24 * 60 * 60;

#[cfg_attr(
    any(windows, target_os = "android", test),
    derive(serde::Serialize, Deserialize)
)]
pub(crate) struct OfflineAccess {
    key: [u8; 32],
    grant: Option<Zeroizing<String>>,
    #[cfg_attr(any(windows, target_os = "android", test), serde(skip))]
    verified: OnceLock<Option<(Uuid, Uuid)>>,
}

impl OfflineAccess {
    pub(crate) fn from_reply(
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
            verified: OnceLock::from(valid.then_some((account, device))),
        })
    }

    pub(crate) fn revoke(&mut self) -> bool {
        let _ = self.verified.take();
        self.grant.take().is_some()
    }

    /// ADR-16: `exp` is a technical expiration of the grant token, not the
    /// term of offline access.  An active account's grant remains valid
    /// indefinitely regardless of `exp` elapsed time; only the pinned-key
    /// signature, account, device, and structural TTL check gate access.
    pub(crate) fn allows(&self, account: Uuid, device: Uuid) -> bool {
        let Some(token) = self.grant.as_deref() else {
            return false;
        };
        // Grants and pinned keys are immutable until replacement or revocation.
        // Never serialize this cache: a restored grant is verified again.
        *self.verified.get_or_init(|| {
            let grant = Grant::parse(token)?;
            let identity = (grant.claims.sub, grant.claims.device_id);
            grant
                .verify(&self.key, identity.0, identity.1)
                .then_some(identity)
        }) == Some((account, device))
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
                .is_some_and(|ttl| (1..=MAX_LIFETIME).contains(&ttl))
            && VerifyingKey::from_bytes(pinned).is_ok_and(|key| {
                key.verify_strict(self.message.as_bytes(), &self.signature)
                    .is_ok()
            })
    }
}

#[cfg(test)]
pub(crate) mod tests;

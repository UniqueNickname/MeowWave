use super::*;
use ed25519_dalek::{Signer, SigningKey};
use serde_json::json;

pub(in crate::auth) fn signed_grant(
    account: Uuid,
    device: Uuid,
    start: u64,
    expiry: u64,
    seed: u8,
) -> String {
    let signer = SigningKey::from_bytes(&[seed; 32]);
    let header = json!({
        "alg":"Ed25519", "typ":"meowwave-offline+jwt",
        "jwk":{"kty":"OKP","crv":"Ed25519","x":URL_SAFE_NO_PAD.encode(signer.verifying_key().as_bytes())}
    });
    let claims = json!({"sub":account,"device_id":device,"iat":start,"exp":expiry});
    let signed = format!(
        "{}.{}",
        URL_SAFE_NO_PAD.encode(header.to_string()),
        URL_SAFE_NO_PAD.encode(claims.to_string())
    );
    format!(
        "{signed}.{}",
        URL_SAFE_NO_PAD.encode(signer.sign(signed.as_bytes()).to_bytes())
    )
}

/// ADR-16: the pinned JWK, subject, device, and strict Ed25519 signature
/// gate the grant.  `exp` is a technical expiration of the token, not the
/// term of offline access — the grant remains valid regardless of elapsed time.
#[test]
fn offline_grant_checks_pin_subject_device_and_signature() {
    let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
    let grant = signed_grant(account, device, 100, 200, 1);
    let access = OfflineAccess::from_reply(None, Some(grant.clone()), account, device).unwrap();
    assert!(access.allows(account, device));
    assert!(!access.allows(Uuid::new_v4(), device));
    assert!(!access.allows(account, Uuid::new_v4()));
    let renewal = signed_grant(account, device, 150, 250, 1);
    let renewed = OfflineAccess::from_reply(Some(&access), Some(renewal), account, device).unwrap();
    assert!(renewed.allows(account, device));
    let long = signed_grant(account, device, 100, 101 + MAX_LIFETIME, 1);
    assert!(OfflineAccess::from_reply(None, Some(long), account, device).is_none());
}

/// ADR-16: an expired grant (`exp` already passed) does not end the local
/// session.  The grant remains valid for an active account indefinitely.
#[test]
fn expired_grant_does_not_end_local_session() {
    let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
    // Grant issued at iat=100, exp=200 — both already passed.
    let grant = signed_grant(account, device, 100, 200, 1);
    let access = OfflineAccess::from_reply(None, Some(grant.clone()), account, device).unwrap();
    // verify() checks structural TTL (exp - iat <= MAX_LIFETIME) and signature;
    // no time-window gate.  The grant remains valid.
    assert!(access.allows(account, device));
    // A zero-expiry grant (inactive account) is rejected even when exp equals iat.
    let inactive = signed_grant(account, device, 100, 100, 1);
    assert!(OfflineAccess::from_reply(None, Some(inactive), account, device).is_none());
}

/// Forgery: a tampered signature is rejected by strict verification.
#[test]
fn forged_signature_is_rejected() {
    let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
    let grant = signed_grant(account, device, 100, 200, 1);
    let (message, _) = grant.rsplit_once('.').unwrap();
    let corrupt = format!("{message}.{}", URL_SAFE_NO_PAD.encode([0; 64]));
    assert!(OfflineAccess::from_reply(None, Some(corrupt), account, device).is_none());
    // A substituted signing key (different seed) is also rejected: the
    // pinned key from the first trusted response does not match.
    let substitute = signed_grant(account, device, 100, 200, 2);
    let valid = signed_grant(account, device, 100, 200, 1);
    let access = OfflineAccess::from_reply(None, Some(valid), account, device).unwrap();
    let replaced =
        OfflineAccess::from_reply(Some(&access), Some(substitute), account, device).unwrap();
    assert_eq!(replaced.key, access.key);
    assert!(!replaced.allows(account, device));
}

/// Revocation: `revoke` takes the grant and blocks further access.
#[test]
fn revocation_takes_the_grant_and_blocks_access() {
    let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
    let grant = signed_grant(account, device, 100, 200, 1);
    let mut access = OfflineAccess::from_reply(None, Some(grant), account, device).unwrap();
    assert!(access.allows(account, device));
    assert!(access.revoke());
    assert!(!access.allows(account, device));
    // Double revoke is a no-op (grant already taken).
    assert!(!access.revoke());
}

#[test]
fn cached_grant_does_not_authorize_another_profile_or_survive_revocation() {
    let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
    let token = signed_grant(account, device, 100, 200, 1);
    let mut access = OfflineAccess::from_reply(None, Some(token), account, device).unwrap();
    let _ = access.verified.take();
    assert!(!access.allows(Uuid::new_v4(), device));
    assert!(access.allows(account, device));
    assert_eq!(access.verified.get(), Some(&Some((account, device))));
    assert!(access.revoke());
    assert!(!access.allows(account, device));
}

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

#[test]
fn offline_grant_checks_pin_subject_device_signature_and_time() {
    let (account, device) = (Uuid::new_v4(), Uuid::new_v4());
    let grant = signed_grant(account, device, 100, 200, 1);
    let access = OfflineAccess::from_reply(None, Some(grant.clone()), account, device).unwrap();
    assert!(access.allows(account, device, 100));
    assert!(!access.allows(account, device, 99));
    assert!(!access.allows(account, device, 200));
    assert!(!access.allows(Uuid::new_v4(), device, 150));
    assert!(!access.allows(account, Uuid::new_v4(), 150));
    let renewal = signed_grant(account, device, 150, 250, 1);
    let renewed = OfflineAccess::from_reply(Some(&access), Some(renewal), account, device).unwrap();
    assert!(renewed.allows(account, device, 220));
    let long = signed_grant(account, device, 100, 101 + MAX_LIFETIME, 1);
    assert!(OfflineAccess::from_reply(None, Some(long), account, device).is_none());

    let substitute = signed_grant(account, device, 100, 200, 2);
    let replaced =
        OfflineAccess::from_reply(Some(&access), Some(substitute), account, device).unwrap();
    assert_eq!(replaced.key, access.key);
    assert!(!replaced.allows(account, device, 150));

    let (message, _) = grant.rsplit_once('.').unwrap();
    let corrupt = format!("{message}.{}", URL_SAFE_NO_PAD.encode([0; 64]));
    assert!(OfflineAccess::from_reply(None, Some(corrupt), account, device).is_none());
}

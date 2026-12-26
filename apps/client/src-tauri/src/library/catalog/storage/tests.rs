use super::*;
use sha2::{Digest, Sha256};

pub(crate) fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[test]
fn object_url_is_digest_only_and_rejects_untrusted_transport() {
    let digest = "a".repeat(64);
    assert_eq!(
        object_url("https://storage.example", &digest, false)
            .unwrap()
            .as_str(),
        format!("https://storage.example/v1/objects/audio/{digest}")
    );
    assert!(object_url("http://127.0.0.1:8788", &digest, false).is_some());
    assert_eq!(
        object_url("https://storage.example", &digest, true)
            .unwrap()
            .path(),
        format!("/v1/objects/cache/{digest}")
    );
    assert!(object_url("http://storage.example", &digest, false).is_none());
    assert!(object_url("https://storage.example/other", &digest, false).is_none());
    assert!(object_url("https://user:secret@storage.example", &digest, false).is_none());
    assert!(object_url("https://storage.example", "../secret", false).is_none());
}

use axum::http::StatusCode;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use ed25519_dalek::Signature;
use ed25519_dalek::VerifyingKey;
use meowwave_server::auth::auth_router;
use serde_json::Value;
use sha2::Digest;
use sha2::Sha256;
use uuid::Uuid;

use super::support::{login, setup, PASSWORD};

#[tokio::test]
async fn issues_device_tokens_and_a_verifiable_grant_using_a_persistent_key() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;
    let device = Uuid::new_v4();
    let (status, session) = login(&router, "127.0.0.1:1234", "ВЛАДЕЛЕЦ", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK, "{session}");
    assert_eq!(session["user"]["role"], "admin");
    assert_eq!(session["user"]["username"], "Владелец");
    assert!(session["user"].get("password_hash").is_none());
    let row: (Vec<u8>, Vec<u8>) = sqlx::query_as("SELECT access_hash, refresh_hash FROM sessions")
        .fetch_one(&database)
        .await
        .unwrap();
    for (stored, field) in [(&row.0, "access_token"), (&row.1, "refresh_token")] {
        let token = session[field].as_str().unwrap();
        assert_eq!(URL_SAFE_NO_PAD.decode(token).unwrap().len(), 32);
        assert_eq!(stored.as_slice(), &Sha256::digest(token)[..]);
    }

    let grant = session["offline_grant"].as_str().unwrap();
    let (signed, signature) = grant.rsplit_once('.').unwrap();
    let (header, payload) = signed.split_once('.').unwrap();
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).unwrap()).unwrap();
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();
    assert_eq!(header["alg"], "Ed25519");
    let public_bytes = URL_SAFE_NO_PAD
        .decode(header["jwk"]["x"].as_str().unwrap())
        .unwrap();
    VerifyingKey::from_bytes(&public_bytes.try_into().unwrap())
        .unwrap()
        .verify_strict(
            signed.as_bytes(),
            &Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).unwrap()).unwrap(),
        )
        .unwrap();
    assert_eq!(claims["sub"], session["user"]["id"]);
    assert_eq!(claims["device_id"], device.to_string());
    assert_eq!(
        claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
        30 * 24 * 60 * 60
    );

    let key_path = directory.path().join("test-signing-key");
    let key_before = std::fs::read(&key_path).unwrap();
    let _reopened_router = auth_router(database.clone(), &key_path).await.unwrap();
    assert_eq!(std::fs::read(&key_path).unwrap(), key_before);
    std::fs::write(&key_path, b"truncated").unwrap();
    assert!(auth_router(database.clone(), &key_path).await.is_err());
    assert_eq!(std::fs::read(&key_path).unwrap(), b"truncated");
    database.close().await;
}

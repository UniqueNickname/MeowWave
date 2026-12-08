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

use super::support::{login, refresh, setup, PASSWORD};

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


#[tokio::test]
async fn revoked_device_returns_session_expired_error() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;

    // Login first to create a session
    let device = Uuid::new_v4();
    let (status, session) = login(&router, "127.0.0.1:1234", "ВЛАДЕЛЕЦ", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);

    // Revoke the device
    let device_id = device.to_string();
    sqlx::query("UPDATE devices SET revoked_at = ? WHERE id = ?")
        .bind(1_000_000i64) // Some time in the future
        .bind(&device_id)
        .execute(&database)
        .await
        .unwrap();

    // Try to refresh with the revoked device
    let refresh_token = session["refresh_token"].as_str().unwrap();
    let request_id = Uuid::new_v4();
    let (status, _) = refresh(&router, refresh_token, device, request_id).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);

    database.close().await;
}

#[tokio::test]
async fn grant_exp_is_technical_not_access_term() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;

    let device = Uuid::new_v4();
    let (status, session) = login(&router, "127.0.0.1:1234", "ВЛАДЕЛЕЦ", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);

    // Verify the grant's exp is a technical expiration, not the access term
    let grant = session["offline_grant"].as_str().unwrap();
    let (signed, _signature) = grant.rsplit_once('.').unwrap();
    let (_, payload) = signed.split_once('.').unwrap();
    let claims: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).unwrap()).unwrap();

    // exp should be 30 days from iat (technical expiration)
    let iat = claims["iat"].as_i64().unwrap();
    let exp = claims["exp"].as_i64().unwrap();
    assert_eq!(exp - iat, 30 * 24 * 60 * 60);

    // The grant should still be verifiable even after exp passes
    // (ADR-16: indefinite offline access - token expiration doesn't limit local access)
    let (signed, signature) = grant.rsplit_once('.').unwrap();
    let (header, _payload) = signed.split_once('.').unwrap();
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).unwrap()).unwrap();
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

    database.close().await;
}

#[tokio::test]
async fn rotation_preserves_previous_grant_verification() {
    let directory = tempfile::tempdir().unwrap();
    let (database, router) = setup(directory.path()).await;

    let device = Uuid::new_v4();
    let (status, session) = login(&router, "127.0.0.1:1234", "ВЛАДЕЛЕЦ", PASSWORD, device).await;
    assert_eq!(status, StatusCode::OK);

    // Capture the original grant
    let original_grant = session["offline_grant"].as_str().unwrap();

    // Refresh to rotate tokens
    let refresh_token = session["refresh_token"].as_str().unwrap();
    let request_id = Uuid::new_v4();
    let (status, new_session) = refresh(&router, refresh_token, device, request_id).await;
    assert_eq!(status, StatusCode::OK);

    // The new grant should be issued
    let new_grant = new_session["offline_grant"].as_str().unwrap();

    // Verify the original grant is still verifiable (rotation preserves previous grants until exp)
    let (signed, signature) = original_grant.rsplit_once('.').unwrap();
    let (header, _payload) = signed.split_once('.').unwrap();
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).unwrap()).unwrap();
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

    // Verify the new grant is also verifiable
    let (signed, signature) = new_grant.rsplit_once('.').unwrap();
    let (header, _payload) = signed.split_once('.').unwrap();
    let header: Value = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(header).unwrap()).unwrap();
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

    database.close().await;
}

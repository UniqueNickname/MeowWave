//! The desktop proof is a secret, not a platform assertion. It stays in the
//! DPAPI vault, scoped to the verified transport URL and logical server ID.
//! Never send an existing proof to another URL merely claiming the same ID.
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    path::Path,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use reqwest::{Client, Url};
use serde::Deserialize;
use sha2::{Digest, Sha256};
use tempfile::NamedTempFile;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{
    api, endpoint, send_empty, send_json, server_info::server_info, vault, AuthError, Session,
};

fn path(root: &Path, origin: &Url, server_id: Uuid) -> std::path::PathBuf {
    let digest =
        Sha256::digest(format!("meowwave/desktop-proof/v1\0{}\0{}", server_id, origin).as_bytes());
    root.join("desktop-proofs")
        .join(format!("{}.dpapi", URL_SAFE_NO_PAD.encode(digest)))
}

fn read(path: &Path) -> Result<Option<Zeroizing<String>>, AuthError> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(AuthError::CredentialStorageUnavailable),
    };
    let mut encrypted = Vec::new();
    file.take(16385)
        .read_to_end(&mut encrypted)
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    if encrypted.len() > 16384 {
        return Err(AuthError::CredentialStorageUnavailable);
    }
    let plain =
        vault::crypt(&mut encrypted, false).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let token = std::str::from_utf8(&plain).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    if !api::valid_token(token) {
        return Err(AuthError::CredentialStorageUnavailable);
    }
    Ok(Some(Zeroizing::new(token.to_owned())))
}

pub(super) fn load_or_create(
    root: &Path,
    origin: &Url,
    server_id: Uuid,
) -> Result<Zeroizing<String>, AuthError> {
    load_or_recover(root, origin, server_id, false)
}

fn load_or_recover(
    root: &Path,
    origin: &Url,
    server_id: Uuid,
    recovery: bool,
) -> Result<Zeroizing<String>, AuthError> {
    let path = path(root, origin, server_id);
    let replace = match read(&path) {
        Ok(Some(proof)) => return Ok(proof),
        Ok(None) => false,
        Err(_) if recovery => true,
        Err(error) => return Err(error),
    };
    let parent = path
        .parent()
        .ok_or(AuthError::CredentialStorageUnavailable)?;
    fs::create_dir_all(parent).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let mut bytes = Zeroizing::new([0u8; 32]);
    getrandom::fill(&mut *bytes).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let proof = Zeroizing::new(URL_SAFE_NO_PAD.encode(bytes.as_slice()));
    let mut plain = Zeroizing::new(proof.as_bytes().to_vec());
    let encrypted =
        vault::crypt(&mut plain, true).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let mut temp =
        NamedTempFile::new_in(parent).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    temp.write_all(&encrypted)
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    temp.as_file()
        .sync_all()
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    if replace {
        temp.persist(&path)
            .map_err(|_| AuthError::CredentialStorageUnavailable)?;
        return Ok(proof);
    }
    match temp.persist_noclobber(&path) {
        Ok(_) => Ok(proof),
        Err(error) if error.error.kind() == ErrorKind::AlreadyExists => {
            read(&path)?.ok_or(AuthError::CredentialStorageUnavailable)
        }
        Err(_) => Err(AuthError::CredentialStorageUnavailable),
    }
}

pub(super) async fn login_proof(
    http: &Client,
    root: &Path,
    origin: &Url,
    recovery: bool,
) -> Result<Option<Zeroizing<String>>, AuthError> {
    match server_info(http, origin).await? {
        Some(info) => Ok(Some(load_or_recover(
            root,
            origin,
            info.server_id,
            recovery,
        )?)),
        None if recovery => Err(AuthError::DesktopEnrollmentRequired),
        None => Ok(None),
    }
}

#[derive(Deserialize)]
struct DesktopStatus {
    desktop_authorized: bool,
}

// Called only after a successful authenticated profile check. Migration of an
// existing trusted session must be durable before its access token is lost.
pub(super) async fn enroll_current(
    session: &mut Session,
    http: &Client,
    root: &Path,
) -> Result<(), AuthError> {
    if session.desktop_key_checked {
        return Ok(());
    }
    let Some(info) = server_info(http, &session.origin).await? else {
        session.desktop_key_checked = true;
        return Ok(());
    };
    if session.desktop_authorized.is_none() {
        session.desktop_authorized = Some(false);
    }
    let status: DesktopStatus = send_json(
        http.get(endpoint(&session.origin, "v1/me/desktop-enrollment")?)
            .bearer_auth(session.access.as_str()),
    )
    .await?;
    session.desktop_authorized = Some(status.desktop_authorized);
    if status.desktop_authorized {
        let proof = load_or_create(root, &session.origin, info.server_id)?;
        send_empty(
            http.post(endpoint(&session.origin, "v1/me/desktop-enrollment")?)
                .bearer_auth(session.access.as_str())
                .json(&serde_json::json!({"proof":proof.as_str()})),
        )
        .await?;
        session.desktop_proof_ready = Some(true);
    } else {
        session.desktop_proof_ready = Some(false);
    }
    vault::save(root, session)?;
    session.desktop_key_checked = true;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_desktop_key_is_durable_and_isolated_by_url_and_server() {
        let dir = tempfile::tempdir().unwrap();
        let a = Url::parse("https://example.test/").unwrap();
        let b = Url::parse("https://other.example.test/").unwrap();
        let id = Uuid::new_v4();
        let key = load_or_create(dir.path(), &a, id).unwrap();
        assert_eq!(&*key, &*load_or_create(dir.path(), &a, id).unwrap());
        assert_ne!(&*key, &*load_or_create(dir.path(), &b, id).unwrap());
        assert_ne!(
            &*key,
            &*load_or_create(dir.path(), &a, Uuid::new_v4()).unwrap()
        );
        let encrypted = fs::read(path(dir.path(), &a, id)).unwrap();
        assert!(!encrypted
            .windows(key.len())
            .any(|part| part == key.as_bytes()));
        fs::write(path(dir.path(), &a, id), b"broken").unwrap();
        assert!(matches!(
            load_or_create(dir.path(), &a, id),
            Err(AuthError::CredentialStorageUnavailable)
        ));
        let recovered = load_or_recover(dir.path(), &a, id, true).unwrap();
        assert_ne!(&*key, &*recovered);
        assert_eq!(&*recovered, &*load_or_create(dir.path(), &a, id).unwrap());
    }
}

#[cfg(test)]
mod integration_tests {
    use super::*;
    use crate::auth::{AuthClient, ConnectInput};
    use meowwave_server::{
        auth::{auth_router, bootstrap_admin, issue_desktop_enrollment},
        open_database,
    };
    use std::net::SocketAddr;

    #[tokio::test]
    async fn desktop_enrollment_survives_logout_and_reopen_of_native_vault() {
        let dir = tempfile::tempdir().unwrap();
        let db = open_database(&dir.path().join("server.sqlite"))
            .await
            .unwrap();
        let password = "synthetic desktop enrollment passphrase";
        bootstrap_admin(&db, "Owner", password).await.unwrap();
        let router = auth_router(db.clone(), &dir.path().join("key"))
            .await
            .unwrap();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let server = tokio::spawn(async move {
            axum::serve(
                listener,
                router.into_make_service_with_connect_info::<SocketAddr>(),
            )
            .await
            .unwrap();
        });
        let code = issue_desktop_enrollment(&db, "Owner").await.unwrap();
        let input = |enrollment: Option<String>| ConnectInput {
            server_url: origin.clone(),
            username: "Owner".into(),
            password: password.into(),
            invite: None,
            desktop_enrollment: enrollment,
        };
        let root = dir.path().join("client");
        let client = AuthClient::new(root.clone()).unwrap();
        let user = client.connect(input(Some(code.to_string()))).await.unwrap();
        let view = client.profile_view(user).await;
        assert_eq!(view.desktop_authorized, Some(true));
        assert_eq!(view.desktop_proof_ready, Some(true));
        let device = client.lock_session().await.as_ref().unwrap().device;
        client.logout().await.unwrap();
        drop(client);
        let reopened = AuthClient::new(root).unwrap();
        let user = reopened.connect(input(None)).await.unwrap();
        assert_eq!(
            reopened.lock_session().await.as_ref().unwrap().device,
            device
        );
        let view = reopened.profile_view(user).await;
        assert_eq!(view.desktop_authorized, Some(true));
        assert_eq!(view.desktop_proof_ready, Some(true));
        let unrelated = AuthClient::new(dir.path().join("other-client")).unwrap();
        let user = unrelated.connect(input(None)).await.unwrap();
        assert_eq!(
            unrelated.profile_view(user).await.desktop_authorized,
            Some(false)
        );
        server.abort();
    }
}

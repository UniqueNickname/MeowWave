//! Desktop QR issuer. No session token is sent to the phone-facing URL; only
//! its public identity is queried before creating the short-lived challenge.
use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::json;
use tauri::State;
use url::Host;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{api, endpoint, send_empty, server_info::server_info, AuthClient, AuthError, Status};

const ROOT: &str = "v1/me/device-pairings";

fn phone_origin(raw: &str) -> Result<Url, AuthError> {
    let url = api::server_url(raw).map_err(|_| AuthError::PairingEndpointInvalid)?;
    if url.scheme() != "https" || url.as_str().len() > 512 {
        return Err(AuthError::PairingEndpointInvalid);
    }
    let unsupported = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|v| v.is_loopback() || v.is_unspecified())
        }
        Some(Host::Domain(host)) => {
            host.eq_ignore_ascii_case("localhost")
                || host
                    .to_ascii_lowercase()
                    .trim_end_matches('.')
                    .ends_with(".localhost")
                || host.eq_ignore_ascii_case("localhost.")
        }
        None => true,
    };
    if unsupported {
        return Err(AuthError::PairingEndpointInvalid);
    }
    Ok(url)
}

#[derive(Deserialize)]
struct Created {
    id: Uuid,
    server_id: Uuid,
    challenge: String,
    expires_at: String,
}

#[derive(Serialize)]
pub(crate) struct PairingQr {
    id: Uuid,
    qr_payload: String,
    expires_at: String,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct PairingStatus {
    state: String,
    expires_at: String,
    device_name: Option<String>,
    code: Option<String>,
}

impl AuthClient {
    pub(crate) async fn create_pairing(&self, phone_url: &str) -> Result<PairingQr, AuthError> {
        if !cfg!(windows) {
            return Err(AuthError::DeviceUnavailable);
        }
        let target = phone_origin(phone_url)?;
        let mut current = self.lock_session().await;
        let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
        if !matches!(session.user.status, Status::Active)
            || session.desktop_authorized != Some(true)
        {
            return Err(AuthError::AuthForbidden);
        }
        // Both identities are read over their own validated transport. Never
        // forward the desktop bearer to the alternate address.
        let issuer_info = server_info(&self.http, &session.origin)
            .await?
            .ok_or(AuthError::PairingServerMismatch)?;
        let target_info = server_info(&self.http, &target)
            .await?
            .ok_or(AuthError::PairingServerMismatch)?;
        if issuer_info.server_id != target_info.server_id {
            return Err(AuthError::PairingServerMismatch);
        }
        let created: Created = session
            .request_json(self, ROOT, 4096, |url| self.http.post(url))
            .await?;
        let challenge = Zeroizing::new(created.challenge);
        if created.server_id != issuer_info.server_id || !api::valid_token(&challenge) {
            return Err(AuthError::PairingServerMismatch);
        }
        // Only this limited, short-lived secret is exported to the QR renderer.
        let qr_payload=json!({"version":1,"server_url":target.as_str(),"server_id":created.server_id,"challenge":challenge.as_str()}).to_string();
        Ok(PairingQr {
            id: created.id,
            qr_payload,
            expires_at: created.expires_at,
        })
    }
}

#[tauri::command]
pub(crate) async fn auth_pairing_create(
    state: State<'_, AuthClient>,
    phone_url: String,
) -> Result<PairingQr, AuthError> {
    state.create_pairing(&phone_url).await
}

#[tauri::command]
pub(crate) async fn auth_pairing_status(
    state: State<'_, AuthClient>,
    pairing_id: Uuid,
) -> Result<PairingStatus, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(&state, &format!("{ROOT}/{pairing_id}"), 4096, |url| {
            state.http.get(url)
        })
        .await
}

#[tauri::command]
pub(crate) async fn auth_pairing_approve(
    state: State<'_, AuthClient>,
    pairing_id: Uuid,
    code: String,
) -> Result<PairingStatus, AuthError> {
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return Err(AuthError::ValidationFailed);
    }
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(
            &state,
            &format!("{ROOT}/{pairing_id}/approve"),
            4096,
            |url| state.http.post(url).json(&json!({"code":code})),
        )
        .await
}

#[tauri::command]
pub(crate) async fn auth_pairing_cancel(
    state: State<'_, AuthClient>,
    pairing_id: Uuid,
) -> Result<(), AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let url = endpoint(&session.origin, &format!("{ROOT}/{pairing_id}"))?;
    let request = |access: &str| state.http.delete(url.clone()).bearer_auth(access);
    let result = match send_empty(request(&session.access)).await {
        Err(AuthError::AuthSessionExpired) => {
            match session.rotate(&state.http, &state.data_root).await {
                Ok(()) => send_empty(request(&session.access)).await,
                Err(error) => Err(error),
            }
        }
        result => result,
    };
    session.handle_auth_result(&state.data_root, result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_phone_address_must_be_https_and_not_loopback() {
        for invalid in [
            "http://127.0.0.1:8787",
            "https://127.0.0.1",
            "https://[::1]",
            "https://localhost",
            "https://localhost.",
            "https://anything.localhost",
            "https://0.0.0.0",
            "https://user:pass@example.com",
        ] {
            assert_eq!(
                phone_origin(invalid),
                Err(AuthError::PairingEndpointInvalid),
                "{invalid}"
            );
        }
        assert_eq!(
            phone_origin("https://music.example.com/base")
                .unwrap()
                .as_str(),
            "https://music.example.com/base/"
        );
    }
}

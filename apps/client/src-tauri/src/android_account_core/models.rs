use serde::{Deserialize, Serialize};
use url::{Host, Url};
use uuid::Uuid;
use zeroize::Zeroizing;

use crate::offline_access::OfflineAccess;

use super::{AccountError, Result};

#[derive(Clone, Deserialize, Serialize)]
pub(super) struct User {
    pub id: Uuid,
    pub username: String,
    pub status: String,
}

#[derive(Deserialize)]
pub(super) struct SessionReply {
    pub user: User,
    pub access_token: Zeroizing<String>,
    pub refresh_token: Zeroizing<String>,
    pub offline_grant: Option<String>,
    pub device_id: Uuid,
    pub desktop_authorized: bool,
}

#[derive(Deserialize, Serialize)]
pub(super) struct Session {
    pub server: Uuid,
    pub origin: Url,
    pub device: Uuid,
    pub user: User,
    pub access: Zeroizing<String>,
    pub refresh: Zeroizing<String>,
    pub pending_refresh: Option<Uuid>,
    offline: Option<OfflineAccess>,
}

impl Session {
    pub(super) fn from_reply(
        server: Uuid,
        origin: Url,
        installation: Uuid,
        reply: SessionReply,
        previous: Option<&Self>,
    ) -> Result<Self> {
        let expected = Uuid::new_v5(
            &installation,
            format!("meowwave/android\0{}", reply.user.id).as_bytes(),
        );
        if reply.desktop_authorized
            || reply.device_id != expected
            || !valid_token(&reply.access_token)
            || !valid_token(&reply.refresh_token)
            || reply.access_token.as_str() == reply.refresh_token.as_str()
            || !matches!(
                reply.user.status.as_str(),
                "active" | "must_change_password"
            )
            || previous.is_some_and(|s| s.user.id != reply.user.id || s.device != reply.device_id)
        {
            return Err(AccountError::UNEXPECTED);
        }
        let offline = OfflineAccess::from_reply(
            previous.and_then(|s| s.offline.as_ref()),
            reply.offline_grant,
            reply.user.id,
            reply.device_id,
        );
        Ok(Self {
            server,
            origin,
            device: reply.device_id,
            user: reply.user,
            access: reply.access_token,
            refresh: reply.refresh_token,
            pending_refresh: None,
            offline,
        })
    }

    pub(super) fn can_read_offline(&self) -> bool {
        self.user.status == "active"
            && self
                .offline
                .as_ref()
                .is_some_and(|grant| grant.allows(self.user.id, self.device))
    }

    pub(super) fn update_user(&mut self, user: User) -> Result<()> {
        if self.user.id != user.id
            || !matches!(user.status.as_str(), "active" | "must_change_password")
        {
            return Err(AccountError::UNEXPECTED);
        }
        if user.status != "active" {
            if let Some(grant) = &mut self.offline {
                grant.revoke();
            }
        }
        self.user = user;
        Ok(())
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(super) struct PairQr {
    version: u8,
    pub server_url: Url,
    pub server_id: Uuid,
    pub challenge: Zeroizing<String>,
}

impl PairQr {
    pub(super) fn parse(raw: &str) -> Result<Self> {
        if raw.len() > 2048 {
            return Err(AccountError::INVALID_QR);
        }
        let raw_value: serde_json::Value =
            serde_json::from_str(raw).map_err(|_| AccountError::INVALID_QR)?;
        let canonical = server_url(
            raw_value["server_url"]
                .as_str()
                .ok_or(AccountError::INVALID_QR)?,
        )
        .map_err(|_| AccountError::INVALID_QR)?;
        let mut qr: Self =
            serde_json::from_value(raw_value).map_err(|_| AccountError::INVALID_QR)?;
        if qr.version != 1 || qr.server_id.is_nil() || !valid_token(&qr.challenge) {
            return Err(AccountError::INVALID_QR);
        }
        qr.server_url = canonical;
        Ok(qr)
    }
}

#[derive(Deserialize, Serialize)]
pub(super) struct PendingPairing {
    pub qr: PairQr,
    pub secret: Zeroizing<String>,
    pub request: Uuid,
    pub name: String,
    pub code: Option<String>,
    pub expires_at: Option<String>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct AccountFile {
    version: u8,
    pub installation: Uuid,
    pub session: Option<Session>,
    pub pairing: Option<PendingPairing>,
    #[serde(default)]
    pub pending_purge: Option<(Uuid, Uuid)>,
}

impl AccountFile {
    pub(super) fn new() -> Self {
        Self {
            version: 1,
            installation: Uuid::new_v4(),
            session: None,
            pairing: None,
            pending_purge: None,
        }
    }

    pub(super) fn parse(raw: &str) -> Result<Self> {
        let data: Self = serde_json::from_str(raw).map_err(|_| AccountError::VAULT)?;
        if data.version != 1
            || data.installation.is_nil()
            || (data.session.is_some() && data.pairing.is_some())
        {
            return Err(AccountError::VAULT);
        }
        Ok(data)
    }

    pub(super) fn view(&self, offline: bool, notice: Option<AccountError>) -> AccountView {
        if let Some(s) = &self.session {
            return AccountView::SignedIn {
                server_id: s.server,
                server_url: s.origin.to_string(),
                account_id: s.user.id,
                username: s.user.username.clone(),
                device_id: s.device,
                must_change_password: s.user.status == "must_change_password",
                offline,
                notice,
            };
        }
        if let Some(p) = &self.pairing {
            return AccountView::Pairing {
                server_url: p.qr.server_url.to_string(),
                device_name: p.name.clone(),
                code: p.code.clone(),
                expires_at: p.expires_at.clone(),
            };
        }
        AccountView::SignedOut
    }
}

#[derive(Serialize)]
#[serde(rename_all = "snake_case", tag = "state")]
pub(crate) enum AccountView {
    SignedOut,
    Pairing {
        server_url: String,
        device_name: String,
        code: Option<String>,
        expires_at: Option<String>,
    },
    SignedIn {
        server_id: Uuid,
        server_url: String,
        account_id: Uuid,
        username: String,
        device_id: Uuid,
        must_change_password: bool,
        offline: bool,
        notice: Option<AccountError>,
    },
}

pub(super) fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub(super) fn server_url(raw: &str) -> Result<Url> {
    let raw = raw.trim();
    if raw.len() > 512 || raw.contains('\\') || raw.chars().any(char::is_control) {
        return Err(AccountError::INVALID_URL);
    }
    let mut url = Url::parse(raw).map_err(|_| AccountError::INVALID_URL)?;
    if url.scheme() != "https"
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AccountError::INVALID_URL);
    }
    let forbidden = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback() || ip.is_unspecified(),
        Some(Host::Ipv6(ip)) => {
            ip.is_loopback()
                || ip.is_unspecified()
                || ip
                    .to_ipv4_mapped()
                    .is_some_and(|ip| ip.is_loopback() || ip.is_unspecified())
        }
        Some(Host::Domain(host)) => {
            let host = host.to_ascii_lowercase();
            let host = host.trim_end_matches('.');
            host == "localhost" || host.ends_with(".localhost")
        }
        None => true,
    };
    if forbidden {
        return Err(AccountError::INVALID_URL);
    }
    if !url.path().ends_with('/') {
        url.path_segments_mut()
            .map_err(|_| AccountError::INVALID_URL)?
            .push("");
    }
    Ok(url)
}

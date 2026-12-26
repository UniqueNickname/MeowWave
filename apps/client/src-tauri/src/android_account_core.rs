//! Native Android account state. The WebView never receives the vault contents,
//! bearer/refresh tokens, claimant secret or offline grant.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use serde::{de::DeserializeOwned, Serialize};
use serde_json::{json, Value};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

#[cfg(any(target_os = "android", test))]
pub(crate) mod downloads;
mod models;
#[cfg(any(target_os = "android", test))]
pub(crate) mod native_reply;
#[cfg(any(target_os = "android", test))]
pub(crate) mod playback;
mod settings;
#[cfg(target_os = "android")]
pub(crate) use settings::AccountDevices;
pub(crate) mod sync;
pub(crate) use models::AccountView;
use models::{server_url, AccountFile, PairQr, PendingPairing, Session, User};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(transparent)]
pub(crate) struct AccountError(pub(crate) &'static str);
pub(crate) type Result<T> = std::result::Result<T, AccountError>;

impl AccountError {
    pub(crate) const VAULT: Self = Self("CREDENTIAL_STORAGE_UNAVAILABLE");
    pub(crate) const INVALID_URL: Self = Self("INVALID_SERVER_URL");
    pub(crate) const INVALID_QR: Self = Self("PAIRING_QR_INVALID");
    pub(crate) const UNEXPECTED: Self = Self("UNEXPECTED_RESPONSE");
    const CONNECTED: Self = Self("AUTH_ALREADY_CONNECTED");
    const SIGNED_OUT: Self = Self("AUTH_SESSION_EXPIRED");
    const PENDING: Self = Self("PAIRING_PENDING");
    const UNAVAILABLE: Self = Self("PAIRING_UNAVAILABLE");

    pub(crate) fn from_code(code: &str) -> Self {
        Self(match code {
            "CREDENTIAL_STORAGE_UNAVAILABLE" => "CREDENTIAL_STORAGE_UNAVAILABLE",
            "SERVER_UNREACHABLE" => "SERVER_UNREACHABLE",
            "SERVER_TLS_INVALID" => "SERVER_TLS_INVALID",
            "PAIRING_SERVER_MISMATCH" => "PAIRING_SERVER_MISMATCH",
            "CAMERA_UNAVAILABLE" => "CAMERA_UNAVAILABLE",
            "AUTH_INVALID_CREDENTIALS" => "AUTH_INVALID_CREDENTIALS",
            "AUTH_SESSION_EXPIRED" => "AUTH_SESSION_EXPIRED",
            "AUTH_REAUTH_REQUIRED" => "AUTH_REAUTH_REQUIRED",
            "ACCOUNT_BLOCKED" => "ACCOUNT_BLOCKED",
            "ACCOUNT_DELETED" => "ACCOUNT_DELETED",
            "DEVICE_REVOKED" => "DEVICE_REVOKED",
            "DEVICE_NOT_FOUND" => "DEVICE_NOT_FOUND",
            "AUTH_SESSION_REVOKED" => "AUTH_SESSION_REVOKED",
            "AUTH_FORBIDDEN" => "AUTH_FORBIDDEN",
            "VALIDATION_FAILED" => "VALIDATION_FAILED",
            "PAIRING_PENDING" => "PAIRING_PENDING",
            "PAIRING_UNAVAILABLE" => "PAIRING_UNAVAILABLE",
            "RATE_LIMIT_EXCEEDED" => "RATE_LIMIT_EXCEEDED",
            "SERVICE_UNAVAILABLE" => "SERVICE_UNAVAILABLE",
            "CURSOR_EXPIRED" => "CURSOR_EXPIRED",
            "SNAPSHOT_NOT_FOUND" => "SNAPSHOT_NOT_FOUND",
            "SNAPSHOT_TOO_LARGE" => "SNAPSHOT_TOO_LARGE",
            "SYNC_CONFLICT" => "SYNC_CONFLICT",
            "PLAYLIST_NOT_FOUND" => "PLAYLIST_NOT_FOUND",
            "SYNC_STORAGE_UNAVAILABLE" => "SYNC_STORAGE_UNAVAILABLE",
            "DOWNLOAD_NO_SPACE" => "DOWNLOAD_NO_SPACE",
            "DOWNLOAD_HASH_OR_FORMAT" => "DOWNLOAD_HASH_OR_FORMAT",
            "DOWNLOAD_IN_USE" => "DOWNLOAD_IN_USE",
            "DOWNLOAD_PART_MISSING" => "DOWNLOAD_PART_MISSING",
            "DOWNLOAD_STALE" => "DOWNLOAD_STALE",
            _ => "UNEXPECTED_RESPONSE",
        })
    }

    fn terminal(self) -> bool {
        matches!(
            self.0,
            "AUTH_SESSION_EXPIRED"
                | "ACCOUNT_BLOCKED"
                | "ACCOUNT_DELETED"
                | "DEVICE_REVOKED"
                | "AUTH_SESSION_REVOKED"
        )
    }

    fn permits_offline(self) -> bool {
        matches!(
            self.0,
            "SERVER_UNREACHABLE"
                | "SERVICE_UNAVAILABLE"
                | "AUTH_REAUTH_REQUIRED"
                | "SERVER_TLS_INVALID"
                | "PAIRING_SERVER_MISMATCH"
        )
    }
}

pub(crate) struct VaultRead {
    pub value: Option<String>,
    pub device_name: String,
}

pub(crate) struct HttpReply {
    pub status: u16,
    pub body: String,
}

pub(crate) trait AccountIo {
    fn purge_profile(&self, server: Uuid, account: Uuid) -> Result<()>;
    fn read(&self) -> Result<VaultRead>;
    fn write(&self, value: &str) -> Result<()>;
    fn request(
        &self,
        method: &str,
        url: &Url,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> Result<HttpReply>;
}

pub(crate) struct AccountCore<'a, I: AccountIo>(pub &'a I);

impl<I: AccountIo> AccountCore<'_, I> {
    fn load(&self) -> Result<(AccountFile, String)> {
        let read = self.0.read()?;
        let mut file = match read.value.map(Zeroizing::new) {
            Some(value) => AccountFile::parse(&value)?,
            None => {
                let file = AccountFile::new();
                self.save(&file)?;
                file
            }
        };
        if let Some((server, account)) = file.pending_purge {
            self.0.purge_profile(server, account)?;
            file.pending_purge = None;
            self.save(&file)?;
        }
        let name: String = read
            .device_name
            .chars()
            .filter(|ch| !ch.is_control())
            .take(100)
            .collect();
        let name = if name.trim().is_empty() {
            "Android".into()
        } else {
            name
        };
        Ok((file, name))
    }

    fn save(&self, file: &AccountFile) -> Result<()> {
        let data = Zeroizing::new(serde_json::to_string(file).map_err(|_| AccountError::VAULT)?);
        self.0.write(&data)
    }

    fn request<T: DeserializeOwned>(
        &self,
        origin: &Url,
        path: &str,
        method: &str,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> Result<T> {
        let target = origin.join(path).map_err(|_| AccountError::INVALID_URL)?;
        let reply = self.0.request(method, &target, bearer, body)?;
        let body = Zeroizing::new(reply.body);
        if !(200..300).contains(&reply.status) {
            let error: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
            return Err(if reply.status >= 500 {
                AccountError("SERVICE_UNAVAILABLE")
            } else {
                AccountError::from_code(error["code"].as_str().unwrap_or(""))
            });
        }
        serde_json::from_str(if body.is_empty() { "null" } else { &body })
            .map_err(|_| AccountError::UNEXPECTED)
    }

    fn identity(&self, origin: &Url, expected: Option<Uuid>) -> Result<Uuid> {
        #[derive(serde::Deserialize)]
        struct Info {
            server_id: Uuid,
        }
        let info: Info = self.request(origin, "v1/server/info", "GET", None, None)?;
        if info.server_id.is_nil() || expected.is_some_and(|id| id != info.server_id) {
            return Err(AccountError("PAIRING_SERVER_MISMATCH"));
        }
        Ok(info.server_id)
    }

    fn end_session(&self, file: &mut AccountFile, error: AccountError) -> Result<()> {
        if error.0 == "ACCOUNT_DELETED" {
            if let Some(session) = file.session.as_ref() {
                file.pending_purge = Some((session.server, session.user.id));
            }
        }
        file.session = None;
        self.save(file)?;
        if let Some((server, account)) = file.pending_purge {
            self.0.purge_profile(server, account)?;
            file.pending_purge = None;
            self.save(file)?;
        }
        Ok(())
    }

    pub(crate) fn status(&self) -> Result<AccountView> {
        let (mut file, _) = self.load()?;
        if file.session.is_none() {
            return Ok(file.view(false, None));
        }
        match self.check_profile(&mut file) {
            Ok(()) => Ok(file.view(false, None)),
            Err(error) if error.terminal() => {
                self.end_session(&mut file, error)?;
                Err(error)
            }
            Err(error)
                if error.permits_offline()
                    && file.session.as_ref().is_some_and(Session::can_read_offline) =>
            {
                Ok(file.view(true, Some(error)))
            }
            Err(error) => Err(error),
        }
    }

    fn check_profile(&self, file: &mut AccountFile) -> Result<()> {
        let current = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        self.identity(&current.origin, Some(current.server))?;
        if current.pending_refresh.is_some() {
            return self.rotate(file);
        }
        let reply: Result<User> =
            self.request(&current.origin, "v1/me", "GET", Some(&current.access), None);
        match reply {
            Ok(user) => {
                file.session.as_mut().unwrap().update_user(user)?;
                self.save(file)
            }
            Err(AccountError::SIGNED_OUT) => self.rotate(file),
            Err(error) => Err(error),
        }
    }

    fn rotate(&self, file: &mut AccountFile) -> Result<()> {
        let current = file.session.as_mut().ok_or(AccountError::SIGNED_OUT)?;
        let reused = current.pending_refresh.is_some();
        let request = *current.pending_refresh.get_or_insert_with(Uuid::new_v4);
        if !reused {
            // Save before sending so a lost response retries the same receipt.
            self.save(file)?;
        }
        let current = file.session.as_ref().unwrap();
        let body = json!({"refresh_token":current.refresh.as_str(),"device_id":current.device,"request_id":request});
        let reply = self.request(
            &current.origin,
            "v1/auth/refresh",
            "POST",
            None,
            Some(&body),
        )?;
        let next = Session::from_reply(
            current.server,
            current.origin.clone(),
            file.installation,
            reply,
            Some(current),
        )?;
        file.session = Some(next);
        self.save(file)
    }

    pub(crate) fn login(&self, raw: &str, username: &str, password: &str) -> Result<AccountView> {
        let (mut file, name) = self.load()?;
        if file.session.is_some() {
            return Err(AccountError::CONNECTED);
        }
        if file.pairing.is_some()
            || username.trim().is_empty()
            || username.chars().count() > 128
            || !(12..=128).contains(&password.chars().count())
        {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        let origin = server_url(raw)?;
        let server = self.identity(&origin, None)?;
        let body = json!({"username": username, "password":password, "device":{
            "id":Uuid::new_v4(), "installation_id":file.installation, "name":name, "platform":"android"
        }});
        let reply = self.request(&origin, "v1/auth/login", "POST", None, Some(&body))?;
        file.session = Some(Session::from_reply(
            server,
            origin,
            file.installation,
            reply,
            None,
        )?);
        self.save(&file)?;
        Ok(file.view(false, None))
    }

    pub(crate) fn scan(&self, scanned: Option<&str>) -> Result<AccountView> {
        let (mut file, name) = self.load()?;
        if file.session.is_some() || file.pairing.is_some() {
            return Err(AccountError::CONNECTED);
        }
        if let Some(raw) = scanned {
            let qr = PairQr::parse(raw)?;
            let mut random = Zeroizing::new([0u8; 32]);
            getrandom::fill(random.as_mut()).map_err(|_| AccountError::VAULT)?;
            file.pairing = Some(PendingPairing {
                qr,
                name,
                secret: Zeroizing::new(URL_SAFE_NO_PAD.encode(random.as_ref())),
                request: Uuid::new_v4(),
                code: None,
                expires_at: None,
            });
            self.save(&file)?;
        }
        Ok(file.view(false, None))
    }

    pub(crate) fn claim(&self) -> Result<AccountView> {
        let (mut file, _) = self.load()?;
        let p = file.pairing.as_ref().ok_or(AccountError::UNAVAILABLE)?;
        self.identity(&p.qr.server_url, Some(p.qr.server_id))?;
        #[derive(serde::Deserialize)]
        struct Claim {
            state: String,
            code: String,
            expires_at: String,
        }
        let body = json!({"challenge":p.qr.challenge.as_str(),"installation_id":file.installation,
            "claim_secret":p.secret.as_str(),"device_name":p.name});
        let reply: Result<Claim> = self.request(
            &p.qr.server_url,
            "v1/auth/device-pairings/claim",
            "POST",
            None,
            Some(&body),
        );
        let reply = match reply {
            Err(AccountError::UNAVAILABLE) => {
                file.pairing = None;
                self.save(&file)?;
                return Err(AccountError::UNAVAILABLE);
            }
            other => other?,
        };
        if !matches!(reply.state.as_str(), "claimed" | "approved")
            || reply.code.len() != 6
            || !reply.code.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(AccountError::UNEXPECTED);
        }
        let p = file.pairing.as_mut().unwrap();
        p.code = Some(reply.code);
        p.expires_at = Some(reply.expires_at);
        self.save(&file)?;
        Ok(file.view(false, None))
    }

    pub(crate) fn poll(&self) -> Result<AccountView> {
        let (mut file, _) = self.load()?;
        let p = file.pairing.as_ref().ok_or(AccountError::UNAVAILABLE)?;
        if p.code.is_none() {
            return Err(AccountError::PENDING);
        }
        self.identity(&p.qr.server_url, Some(p.qr.server_id))?;
        let body = json!({"challenge":p.qr.challenge.as_str(),"installation_id":file.installation,
            "claim_secret":p.secret.as_str(),"request_id":p.request});
        let reply = self.request(
            &p.qr.server_url,
            "v1/auth/device-pairings/redeem",
            "POST",
            None,
            Some(&body),
        );
        match reply {
            Ok(reply) => {
                file.session = Some(Session::from_reply(
                    p.qr.server_id,
                    p.qr.server_url.clone(),
                    file.installation,
                    reply,
                    None,
                )?);
                file.pairing = None;
                self.save(&file)?;
            }
            Err(AccountError::PENDING) => {}
            Err(AccountError::UNAVAILABLE) => {
                file.pairing = None;
                self.save(&file)?;
                return Err(AccountError::UNAVAILABLE);
            }
            Err(error) => return Err(error),
        }
        Ok(file.view(false, None))
    }

    pub(crate) fn cancel(&self) -> Result<AccountView> {
        let (mut file, _) = self.load()?;
        file.pairing = None;
        self.save(&file)?;
        Ok(file.view(false, None))
    }

    pub(crate) fn logout(&self) -> Result<AccountView> {
        let (mut file, _) = self.load()?;
        if file.session.is_some() {
            // If online, use the current (possibly rotated) bearer to revoke
            // the actual session. A network failure must not block local exit.
            let online = self.check_profile(&mut file).is_ok();
            let current = file.session.take().ok_or(AccountError::SIGNED_OUT)?;
            self.save(&file)?;
            if online {
                let _ = self.request::<Value>(
                    &current.origin,
                    "v1/auth/logout",
                    "POST",
                    Some(&current.access),
                    None,
                );
            }
        }
        file.pairing = None;
        self.save(&file)?;
        Ok(file.view(false, None))
    }

    pub(crate) fn change_password(
        &self,
        current_password: &str,
        new_password: &str,
    ) -> Result<AccountView> {
        let (mut file, _) = self.load()?;
        self.check_profile(&mut file)?;
        let current = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        let body = json!({"current_password":current_password,"new_password":new_password});
        self.request::<Value>(
            &current.origin,
            "v1/auth/password",
            "POST",
            Some(&current.access),
            Some(&body),
        )?;
        file.session = None;
        self.save(&file)?;
        Ok(file.view(false, None))
    }
}

#[cfg(test)]
mod tests;

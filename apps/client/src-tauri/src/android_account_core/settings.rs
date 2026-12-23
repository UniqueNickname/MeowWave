use super::{models::SessionReply, *};
use serde::Deserialize;

#[derive(Deserialize, Serialize)]
struct Device {
    id: Uuid,
    name: String,
    platform: String,
    last_seen_at: String,
    revoked_at: Option<String>,
}

#[derive(Deserialize, Serialize)]
struct Page {
    items: Vec<Device>,
    next_cursor: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct AccountDevices {
    current_device_id: Uuid,
    #[serde(flatten)]
    page: Page,
}

impl<I: AccountIo> AccountCore<'_, I> {
    /// Changing the address does not change the account or the profile key.
    /// The new origin never receives the old bearer, refresh or pairing secret.
    pub(crate) fn change_server(&self, raw: &str, password: &str) -> Result<AccountView> {
        let (mut file, name) = self.load()?;
        let current = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if current.user.status != "active" {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let origin = server_url(raw)?;
        if origin == current.origin {
            return self.status();
        }
        if !(12..=128).contains(&password.chars().count()) {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        let server = self.identity(&origin, Some(current.server))?;
        let body = json!({
            "username":current.user.username,"password":password,
            "device":{"id":Uuid::new_v4(),"installation_id":file.installation,"name":name,"platform":"android"}
        });
        let reply: SessionReply =
            self.request(&origin, "v1/auth/login", "POST", None, Some(&body))?;
        // Never allow an address edit to silently switch accounts.
        let next = Session::from_reply(server, origin, file.installation, reply, Some(current))?;
        file.session = Some(next);
        self.save(&file)?;
        Ok(file.view(false, None))
    }

    fn personal_request<T: DeserializeOwned>(
        &self,
        file: &mut AccountFile,
        path: &str,
        method: &str,
    ) -> Result<T> {
        if let Err(error) = self.check_profile(file) {
            if error.terminal() {
                self.end_session(file, error)?;
            }
            return Err(error);
        }
        let current = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if current.user.status != "active" {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let result = match self.request(&current.origin, path, method, Some(&current.access), None)
        {
            Err(AccountError::SIGNED_OUT) => match self.rotate(file) {
                Ok(()) => {
                    let current = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
                    self.request(&current.origin, path, method, Some(&current.access), None)
                }
                Err(error) => Err(error),
            },
            result => result,
        };
        if let Err(error) = &result {
            if error.terminal() {
                self.end_session(file, *error)?;
            }
        }
        result
    }

    pub(crate) fn devices(&self, cursor: Option<&str>) -> Result<AccountDevices> {
        let (mut file, _) = self.load()?;
        let mut path = "v1/me/devices?limit=20".to_string();
        if let Some(cursor) = cursor {
            if cursor.is_empty()
                || cursor.len() > 4096
                || !cursor
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            {
                return Err(AccountError("VALIDATION_FAILED"));
            }
            path.push_str("&cursor=");
            path.push_str(cursor);
        }
        let page: Page = self.personal_request(&mut file, &path, "GET")?;
        if page.items.len() > 20
            || page.next_cursor.as_ref().is_some_and(|next| {
                next.is_empty() || next.len() > 4096 || Some(next.as_str()) == cursor
            })
            || page
                .items
                .iter()
                .any(|d| d.id.is_nil() || !matches!(d.platform.as_str(), "android" | "windows"))
        {
            return Err(AccountError::UNEXPECTED);
        }
        Ok(AccountDevices {
            current_device_id: file
                .session
                .as_ref()
                .ok_or(AccountError::SIGNED_OUT)?
                .device,
            page,
        })
    }

    pub(crate) fn revoke_device(&self, id: Uuid) -> Result<()> {
        let (mut file, _) = self.load()?;
        if id.is_nil() || file.session.as_ref().is_some_and(|s| s.device == id) {
            return Err(AccountError("VALIDATION_FAILED"));
        }
        self.personal_request::<Value>(&mut file, &format!("v1/me/devices/{id}"), "DELETE")?;
        Ok(())
    }
}

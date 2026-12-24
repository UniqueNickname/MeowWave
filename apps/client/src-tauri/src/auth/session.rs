use super::*;

impl Session {
    pub(crate) fn has_offline_grant(&self) -> bool {
        self.offline.is_some()
    }

    pub(crate) fn can_read_offline(&self) -> bool {
        matches!(self.user.status, Status::Active)
            && self
                .offline
                .as_ref()
                .is_some_and(|offline| offline.allows(self.user.id, self.device))
    }

    fn revoke_offline(&mut self, data_root: &Path) -> Result<(), AuthError> {
        if self.offline.as_mut().is_some_and(OfflineAccess::revoke) {
            if let Err(error) = vault::save(data_root, self) {
                vault::invalidate(data_root)?;
                return Err(error);
            }
        }
        Ok(())
    }

    pub(super) fn invalidate_access(&mut self, data_root: &Path) -> Result<(), AuthError> {
        if let Some(offline) = self.offline.as_mut() {
            offline.revoke();
        }
        self.access.clear();
        self.refresh.clear();
        vault::invalidate(data_root)
    }

    pub(crate) fn handle_auth_result<T>(
        &mut self,
        data_root: &Path,
        result: Result<T, AuthError>,
    ) -> Result<T, AuthError> {
        if let Some(error) = result.as_ref().err().filter(|error| error.ends_session()) {
            eprintln!("MeowWave: session invalidated by server response: {error:?}");
            self.invalidate_access(data_root)?;
        }
        result
    }

    pub(super) async fn profile(
        &mut self,
        http: &Client,
        data_root: &Path,
    ) -> Result<User, AuthError> {
        let url = endpoint(&self.origin, "v1/me")?;
        let user: User = match send_json(http.get(url).bearer_auth(self.access.as_str())).await {
            Err(AuthError::AuthSessionExpired) => {
                self.rotate(http, data_root).await?;
                self.user.clone()
            }
            result => result?,
        };
        if self.user.id != user.id {
            return Err(AuthError::UnexpectedResponse);
        }
        let username_changed = self.user.username != user.username;
        self.user = user;
        if username_changed {
            vault::save(data_root, self)?;
        }
        if !matches!(self.user.status, Status::Active) {
            self.revoke_offline(data_root)?;
        } else if self.offline.is_none() {
            // Upgrade sessions saved before the client stored offline grants.
            if let Err(error) = self.rotate(http, data_root).await {
                if !error.is_unavailable() {
                    return Err(error);
                }
            }
        }
        #[cfg(windows)]
        if matches!(self.user.status, Status::Active) && !self.desktop_key_checked {
            // Optional migration must not destroy an otherwise valid session.
            // A failed proof write is surfaced via the profile status, not logout.
            if let Err(error) = super::desktop_proof::enroll_current(self, http, data_root).await {
                if self.desktop_authorized == Some(true) {
                    self.desktop_proof_ready = Some(false);
                }
                if error != AuthError::AuthForbidden {
                    eprintln!("MeowWave: desktop credential migration pending: {error:?}");
                }
            }
        }
        Ok(self.user.clone())
    }

    pub(super) async fn logout(
        &mut self,
        http: &Client,
        data_root: &Path,
    ) -> Result<(), AuthError> {
        let url = endpoint(&self.origin, "v1/auth/logout")?;
        match send_empty(http.post(url.clone()).bearer_auth(self.access.as_str())).await {
            Err(AuthError::AuthSessionExpired) => {
                self.rotate(http, data_root).await?;
                send_empty(http.post(url).bearer_auth(self.access.as_str())).await
            }
            result => result,
        }
    }

    pub(crate) async fn rotate(
        &mut self,
        http: &Client,
        data_root: &Path,
    ) -> Result<(), AuthError> {
        let request_id = match self.pending_refresh {
            Some(request_id) => request_id,
            None => {
                let request_id = Uuid::new_v4();
                self.pending_refresh = Some(request_id);
                if let Err(error) = vault::save(data_root, self) {
                    self.pending_refresh = None;
                    return Err(error);
                }
                request_id
            }
        };
        let request =
            http.post(endpoint(&self.origin, "v1/auth/refresh")?)
                .json(&serde_json::json!({
                    "refresh_token": self.refresh.as_str(),
                    "device_id": self.device,
                    "request_id": request_id,
                }));
        let result = send_json(request).await;
        let reply: SessionReply = self.handle_auth_result(data_root, result)?;
        if self.user.id != reply.user.id {
            return Err(AuthError::UnexpectedResponse);
        }
        let mut next =
            reply.into_session(self.origin.clone(), self.device, self.offline.as_ref())?;
        if next.desktop_authorized == self.desktop_authorized {
            next.desktop_proof_ready = self.desktop_proof_ready;
            next.desktop_key_checked = self.desktop_key_checked;
        }
        if let Err(error) = vault::save(data_root, &next) {
            if !next.can_read_offline() {
                self.invalidate_access(data_root)?;
            }
            return Err(error);
        }
        *self = next;
        Ok(())
    }
}

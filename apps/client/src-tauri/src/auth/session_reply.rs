use reqwest::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{api::valid_token, AuthError, OfflineAccess, Session, SessionReply};

impl SessionReply {
    pub(crate) fn into_session(
        self,
        origin: Url,
        device: Uuid,
        previous: Option<&OfflineAccess>,
    ) -> Result<Session, AuthError> {
        let access = Zeroizing::new(self.access_token);
        let refresh = Zeroizing::new(self.refresh_token);
        if !valid_token(&access)
            || !valid_token(&refresh)
            || self.device_id.is_some_and(|id| id != device)
        {
            return Err(AuthError::UnexpectedResponse);
        }
        let offline = OfflineAccess::from_reply(previous, self.offline_grant, self.user.id, device);
        Ok(Session {
            origin,
            device,
            access,
            refresh,
            pending_refresh: None,
            user: self.user,
            desktop_authorized: self.desktop_authorized,
            desktop_proof_ready: None,
            desktop_key_checked: false,
            offline,
        })
    }
}

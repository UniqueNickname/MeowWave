use super::{OfflineAccess, Session, Url, User, Uuid, Zeroizing};

impl Session {
    pub(crate) fn fixture(
        origin: Url,
        device: Uuid,
        access: Zeroizing<String>,
        refresh: Zeroizing<String>,
        user: User,
        offline: Option<OfflineAccess>,
    ) -> Self {
        Self {
            origin,
            device,
            access,
            refresh,
            pending_refresh: None,
            desktop_authorized: None,
            desktop_proof_ready: None,
            desktop_key_checked: false,
            user,
            offline,
        }
    }
    pub(crate) fn replace_test_offline(
        &mut self,
        offline: Option<OfflineAccess>,
    ) -> Option<OfflineAccess> {
        std::mem::replace(&mut self.offline, offline)
    }
}

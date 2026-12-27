//! The server is the authority for new external requests. Never persist
//! permission across logout, reconnect, a missing endpoint, or a stale reply.
use meowwave_native_music::provider_registry::central::{
    SourceId, SourceOperation, SourceSnapshot,
};

use crate::auth::{api::ReadProfile, AuthClient};

pub(crate) async fn fresh(auth: &AuthClient) -> SourceSnapshot {
    let mut profile = {
        let session = auth.lock_session().await;
        let Some(session) = session.as_ref() else {
            return SourceSnapshot::unavailable();
        };
        ReadProfile::new(session)
    };
    let snapshot = profile
        .request::<SourceSnapshot>(auth, "v1/source-policy", 16384, |url| {
            auth.http.get(url).header("x-hitmos-mirrors", "1")
        })
        .await;
    let session = auth.lock_session().await;
    if session.as_ref().is_some_and(|s| profile.matches(s)) {
        snapshot.unwrap_or_else(|_| SourceSnapshot::unavailable())
    } else {
        SourceSnapshot::unavailable()
    }
}

pub(crate) async fn allows(
    auth: &AuthClient,
    operation: SourceOperation,
    source: SourceId,
) -> bool {
    fresh(auth).await.allows(operation, source)
}

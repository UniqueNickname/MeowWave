use std::time::SystemTime;

use zeroize::Zeroizing;

use super::*;
use crate::auth::{offline::tests::signed_grant, OfflineAccess, Role, Status, User};

fn session(origin: &Url, user: Uuid, device: Uuid) -> Session {
    let user = User {
        id: user,
        username: "profile".into(),
        role: Role::User,
        status: Status::Active,
        version: 1,
    };
    let now = SystemTime::UNIX_EPOCH.elapsed().unwrap().as_secs();
    let grant = signed_grant(user.id, device, now, now + 60, 1);
    let offline = OfflineAccess::from_reply(None, Some(grant), user.id, device);
    Session::fixture(
        origin.clone(),
        device,
        Zeroizing::new(String::new()),
        Zeroizing::new(String::new()),
        user,
        offline,
    )
}

#[tokio::test]
async fn stale_profile_leases_fail_after_account_or_device_changes() {
    let root = tempfile::tempdir().unwrap();
    let client = AuthClient::new(root.path().to_owned()).unwrap();
    let origin = Url::parse("http://127.0.0.1:8787/").unwrap();
    let [account, other_account, device, other_device] = std::array::from_fn(|_| Uuid::new_v4());
    *client.lock_session().await = Some(session(&origin, account, device));
    let scope = profile_scope(&client).await.unwrap();
    let local_scope = LocalProfile::open(&client, None)
        .await
        .unwrap()
        .scope
        .clone();
    assert!(hold_profile_scope(&client, &scope).await.is_ok());

    // Same database path for another device on this account does not grant a lease.
    *client.lock_session().await = Some(session(&origin, account, other_device));
    let other = profile_scope(&client).await.unwrap();
    assert_eq!(other.path, scope.path);
    assert_ne!(other.device, scope.device);
    assert!(matches!(
        hold_profile_scope(&client, &scope).await,
        Err(AuthError::AuthSessionExpired)
    ));
    assert!(matches!(
        LocalProfile::open(&client, Some(&local_scope)).await,
        Err(AuthError::AuthSessionExpired)
    ));

    *client.lock_session().await = Some(session(&origin, other_account, device));
    assert_ne!(profile_scope(&client).await.unwrap().path, scope.path);
    assert!(matches!(
        LocalProfile::open(&client, Some(&local_scope)).await,
        Err(AuthError::AuthSessionExpired)
    ));
}

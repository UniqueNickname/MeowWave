//! Read-only Yandex Music connector. Credentials never cross the MeowWave API.
use std::time::{Duration, Instant};

use reqwest::Url;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{AuthClient, AuthError, Session, Status};

mod browser;
mod provider;
use provider::{
    api, collections, label, oauth, oauth_config, playlist, public_playlist, read_tracks, request,
    saved_items, valid_id, verify,
};

#[cfg(windows)]
mod storage;

#[cfg(not(windows))]
mod storage {
    use super::{AuthError, Link, Owner};
    use std::path::Path;

    pub(super) fn load(_: &Path, _: &Owner) -> Result<Option<Link>, AuthError> {
        Ok(None)
    }
    pub(super) fn update(_: &Path, _: &Owner, _: Option<&Link>) -> Result<(), AuthError> {
        Ok(())
    }
}

const MAX_TRACKS: usize = 5000;

#[derive(Clone, PartialEq, Eq)]
struct Owner(Url, Uuid, Uuid);

impl Owner {
    fn new(session: &Session) -> Self {
        Self(session.origin.clone(), session.user.id, session.device)
    }
}

#[derive(Deserialize, Serialize)]
struct Link {
    token: Zeroizing<String>,
    uid: String,
    login: String,
}

struct Pending {
    code: Zeroizing<String>,
    expires: Instant,
    next_poll: Instant,
    interval: Duration,
    remember: bool,
}

#[derive(Default)]
pub(super) struct YandexState {
    owner: Option<Owner>,
    link: Option<Link>,
    pending: Option<Pending>,
}

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum YandexAction {
    Status,
    Connect {
        token: String,
        #[serde(default)]
        remember: bool,
    },
    Start {
        #[serde(default)]
        remember: bool,
    },
    Poll,
    CancelLogin,
    OpenDevicePage,
    Disconnect,
    Collections,
    Saved {
        collection_kind: SavedKind,
    },
    Tracks {
        collection_id: String,
    },
    PublicPlaylist {
        url: String,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SavedKind {
    Albums,
    Artists,
}

#[tauri::command]
pub(crate) async fn yandex_music(
    state: State<'_, AuthClient>,
    action: YandexAction,
) -> Result<Value, AuthError> {
    let current = state.session.lock().await;
    let session = current
        .as_ref()
        .filter(|s| matches!(s.user.status, Status::Active) && !s.access.is_empty())
        .ok_or(AuthError::AuthSessionExpired)?;
    let owner = Owner::new(session);
    let mut yandex = state.yandex.lock().await;
    if yandex.owner.as_ref() != Some(&owner) {
        *yandex = YandexState {
            owner: Some(owner.clone()),
            link: if matches!(&action, YandexAction::Disconnect) {
                None
            } else {
                storage::load(&state.data_root, &owner)?
            },
            pending: None,
        };
    }
    // Do not keep the MeowWave session locked during provider network requests.
    drop(current);
    let result = match action {
        YandexAction::Status => Ok(json!({
            "login": yandex.link.as_ref().map(|link| &link.login),
            "device_login": oauth_config().is_some(),
            "remember_supported": cfg!(windows),
            "open_browser_supported": browser::SUPPORTED
        })),
        YandexAction::OpenDevicePage => {
            browser::open()?;
            Ok(json!({}))
        }
        YandexAction::CancelLogin => {
            yandex.pending = None;
            Ok(json!({}))
        }
        YandexAction::Disconnect => {
            storage::update(&state.data_root, &owner, None)?;
            yandex.link = None;
            yandex.pending = None;
            Ok(json!({}))
        }
        YandexAction::Connect { token, remember } => {
            let link = verify(&state, Zeroizing::new(token)).await?;
            storage::update(&state.data_root, &owner, remember.then_some(&link))?;
            let result = json!({"login":link.login});
            yandex.link = Some(link);
            yandex.pending = None;
            Ok(result)
        }
        YandexAction::Start { remember } => {
            let (id, _) = oauth_config().ok_or(AuthError::ValidationFailed)?;
            yandex.pending = None;
            let device = owner.2.to_string();
            let result = oauth(
                &state,
                "device/code",
                &[
                    ("client_id", &id),
                    ("device_id", &device),
                    ("device_name", "MeowWave"),
                ],
            )
            .await?;
            let code = result["device_code"]
                .as_str()
                .ok_or(AuthError::UnexpectedResponse)?;
            let user_code = label(&result["user_code"], 64).ok_or(AuthError::UnexpectedResponse)?;
            let expires = result["expires_in"].as_u64().unwrap_or(300).clamp(1, 1800);
            let interval =
                Duration::from_secs(result["interval"].as_u64().unwrap_or(5).clamp(1, 60));
            let now = Instant::now();
            yandex.pending = Some(Pending {
                code: Zeroizing::new(code.to_owned()),
                expires: now + Duration::from_secs(expires),
                next_poll: now + interval,
                interval,
                remember,
            });
            Ok(json!({"user_code":user_code,"expires_in":expires,"interval":interval.as_secs()}))
        }
        YandexAction::Poll => {
            let (id, secret) = oauth_config().ok_or(AuthError::ValidationFailed)?;
            let pending = yandex.pending.as_mut().ok_or(AuthError::ValidationFailed)?;
            let now = Instant::now();
            if now >= pending.expires {
                yandex.pending = None;
                return Err(AuthError::YandexUnauthorized);
            }
            if now < pending.next_poll {
                return Ok(json!({"pending":true,"retry_after":pending.interval.as_secs()}));
            }
            pending.next_poll = now + pending.interval;
            let response = oauth(
                &state,
                "token",
                &[
                    ("grant_type", "device_code"),
                    ("code", pending.code.as_str()),
                    ("client_id", &id),
                    ("client_secret", secret.as_str()),
                ],
            )
            .await?;
            if let Some(token) = response["access_token"].as_str() {
                let remember = pending.remember;
                let link = verify(&state, Zeroizing::new(token.to_owned())).await?;
                storage::update(&state.data_root, &owner, remember.then_some(&link))?;
                let result = json!({"login":link.login});
                yandex.link = Some(link);
                yandex.pending = None;
                Ok(result)
            } else if matches!(
                response["error"].as_str(),
                Some("authorization_pending" | "slow_down")
            ) {
                if response["error"] == "slow_down" {
                    pending.interval += Duration::from_secs(5);
                    pending.next_poll = Instant::now() + pending.interval;
                }
                Ok(json!({"pending":true,"retry_after":pending.interval.as_secs()}))
            } else {
                yandex.pending = None;
                Err(AuthError::YandexUnauthorized)
            }
        }
        YandexAction::Collections => {
            let link = yandex.link.as_ref().ok_or(AuthError::YandexUnauthorized)?;
            Ok(json!({"collections":collections(&state, link).await?}))
        }
        YandexAction::Saved {
            collection_kind: kind,
        } => {
            let link = yandex.link.as_ref().ok_or(AuthError::YandexUnauthorized)?;
            let suffix = match &kind {
                SavedKind::Albums => "albums",
                SavedKind::Artists => "artists",
            };
            let data = api(request(
                &state,
                &format!("users/{}/likes/{suffix}", link.uid),
                Some(link),
            ))
            .await?;
            let total = data.as_array().ok_or(AuthError::UnexpectedResponse)?.len();
            if total > MAX_TRACKS {
                return Err(AuthError::SnapshotTooLarge);
            }
            let items = saved_items(&data, &kind).ok_or(AuthError::UnexpectedResponse)?;
            Ok(json!({"items":items, "omitted":total-items.len()}))
        }
        YandexAction::Tracks { collection_id } => {
            let link = yandex.link.as_ref().ok_or(AuthError::YandexUnauthorized)?;
            if collection_id == "likes" {
                let result = api(request(
                    &state,
                    &format!("users/{}/likes/tracks", link.uid),
                    Some(link),
                ))
                .await?;
                let rows = result["library"]["tracks"]
                    .as_array()
                    .ok_or(AuthError::UnexpectedResponse)?;
                let tracks = read_tracks(&state, rows, Some(link)).await?;
                Ok(
                    json!({"title":"Мне нравится","tracks":tracks,"omitted":rows.len()-tracks.len()}),
                )
            } else if collection_id == "wave" {
                let data = api(request(
                    &state,
                    "rotor/station/user:onyourwave/tracks?settings2=true",
                    Some(link),
                ))
                .await?;
                let rows = data["sequence"]
                    .as_array()
                    .ok_or(AuthError::UnexpectedResponse)?;
                let tracks = read_tracks(&state, rows, Some(link)).await?;
                Ok(json!({"title":"Моя волна","tracks":tracks,"omitted":rows.len()-tracks.len()}))
            } else if valid_id(&collection_id) {
                playlist(&state, &link.uid, &collection_id, Some(link)).await
            } else {
                Err(AuthError::ValidationFailed)
            }
        }
        YandexAction::PublicPlaylist { url } => {
            let (owner, kind) = public_playlist(&url).ok_or(AuthError::ValidationFailed)?;
            playlist(&state, &owner, &kind, None).await
        }
    };
    drop(yandex);
    let current = state.session.lock().await;
    if !current.as_ref().is_some_and(|session| {
        Owner::new(session) == owner
            && matches!(session.user.status, Status::Active)
            && !session.access.is_empty()
    }) {
        return Err(AuthError::AuthSessionExpired);
    }
    result
}

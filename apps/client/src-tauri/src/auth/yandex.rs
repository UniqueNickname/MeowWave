//! Read-only Yandex Music connector. Credentials never cross the MeowWave API.
use std::time::{Duration, Instant};

use reqwest::{RequestBuilder, Url};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::State;
use uuid::Uuid;
use zeroize::Zeroizing;

use super::{AuthClient, AuthError, Session, Status};

#[cfg(windows)]
mod storage;

#[cfg(not(windows))]
mod storage {
    use super::{AuthError, Link, Owner};
    use std::path::Path;

    pub(super) fn load(_: &Path, _: &Owner) -> Result<Option<Link>, AuthError> { Ok(None) }
    pub(super) fn update(_: &Path, _: &Owner, _: Option<&Link>) -> Result<(), AuthError> { Ok(()) }
}

const API: &str = "https://api.music.yandex.net";
const OAUTH: &str = "https://oauth.yandex.ru";
const LIMIT: usize = 8 * 1024 * 1024;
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
    Connect { token: String, #[serde(default)] remember: bool },
    Start { #[serde(default)] remember: bool },
    Poll,
    Disconnect,
    Collections,
    Saved { collection_kind: SavedKind },
    Tracks { collection_id: String },
    PublicPlaylist { url: String },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SavedKind {
    Albums,
    Artists,
}

#[derive(Serialize)]
struct SavedItem {
    id: String,
    title: String,
    artist: Option<String>,
}

fn saved_items(result: &Value, kind: &SavedKind) -> Option<Vec<SavedItem>> {
    let rows = result.as_array()?;
    let mut seen = std::collections::HashSet::new();
    Some(rows.iter().take(MAX_TRACKS).filter_map(|row| {
        let entity = match kind {
            SavedKind::Albums => &row["album"],
            SavedKind::Artists => &row["artist"],
        };
        let entity = if entity.is_object() { entity } else { row };
        let id = numeric_id(&entity["id"])?;
        if !seen.insert(id.clone()) { return None; }
        let (title, artist) = match kind {
            SavedKind::Albums => (
                label(&entity["title"], 300)?,
                entity["artists"].as_array().and_then(|artists| artists.first())
                    .and_then(|artist| label(&artist["name"], 128)),
            ),
            SavedKind::Artists => (label(&entity["name"], 128)?, None),
        };
        Some(SavedItem { id, title, artist })
    }).collect())
}

#[derive(Serialize)]
struct Collection {
    id: String,
    title: String,
    count: Option<u64>,
}

#[derive(Clone, Serialize)]
struct Track {
    provider_ref: String,
    title: String,
    artists: Vec<String>,
    duration_ms: Option<u64>,
    available: bool,
}

fn numeric_id(value: &Value) -> Option<String> {
    let id = value.as_str().map(str::to_owned).or_else(|| value.as_u64().map(|n| n.to_string()))?;
    valid_id(&id).then_some(id)
}

fn valid_id(id: &str) -> bool {
    !id.is_empty() && id.len() <= 20 && id.bytes().all(|b| b.is_ascii_digit())
}

fn valid_owner(value: &str) -> bool {
    !value.is_empty() && value.len() <= 64
        && value.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

fn label(value: &Value, limit: usize) -> Option<String> {
    let value = value.as_str()?.trim();
    (!value.is_empty() && value.chars().count() <= limit && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

fn track(value: &Value) -> Option<Track> {
    if value["type"].as_str().is_some_and(|kind| kind != "music") {
        return None;
    }
    let id = numeric_id(&value["id"])?;
    let mut title = label(&value["title"], 300)?;
    if let Some(version) = label(&value["version"], 100) {
        title = format!("{title} ({version})");
        if title.chars().count() > 300 {
            return None;
        }
    }
    let artists: Vec<_> = value["artists"].as_array()?.iter()
        .filter_map(|artist| label(&artist["name"], 128)).take(20).collect();
    if artists.is_empty() {
        return None;
    }
    Some(Track {
        provider_ref: format!("yandex:{id}"),
        title,
        artists,
        duration_ms: value["durationMs"].as_u64().filter(|ms| (1..=86_400_000).contains(ms)),
        available: value["available"].as_bool().unwrap_or(true),
    })
}

fn public_playlist(raw: &str) -> Option<(String, String)> {
    let url = Url::parse(raw.trim()).ok()?;
    if url.scheme() != "https" || !matches!(url.host_str(), Some("music.yandex.ru" | "music.yandex.com"))
        || !url.username().is_empty() || url.password().is_some() || url.port().is_some() {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.collect();
    match parts.as_slice() {
        ["users", owner, "playlists", kind] if valid_owner(owner) && valid_id(kind) =>
            Some(((*owner).into(), (*kind).into())),
        _ => None,
    }
}

async fn body(request: RequestBuilder) -> Result<Value, AuthError> {
    let mut response = request.send().await.map_err(|_| AuthError::ServerUnreachable)?;
    let status = response.status();
    if status.as_u16() == 429 {
        return Err(AuthError::RateLimitExceeded);
    }
    if status.as_u16() == 401 || status.as_u16() == 403 {
        return Err(AuthError::YandexUnauthorized);
    }
    if !status.is_success() && status.as_u16() != 400 {
        return Err(AuthError::ServiceUnavailable);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| AuthError::UnexpectedResponse)? {
        if bytes.len() + chunk.len() > LIMIT {
            return Err(AuthError::SnapshotTooLarge);
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| AuthError::UnexpectedResponse)
}

async fn api(request: RequestBuilder) -> Result<Value, AuthError> {
    let mut value = body(request.header("Accept-Language", "ru")).await?;
    if let Some(result) = value.as_object_mut().and_then(|object| object.remove("result")) {
        return Ok(result);
    }
    Err(AuthError::UnexpectedResponse)
}

fn request(state: &AuthClient, path: &str, link: Option<&Link>) -> RequestBuilder {
    let request = state.http.get(format!("{API}/{path}"));
    match link {
        Some(link) => request.header("Authorization", format!("OAuth {}", link.token.as_str())),
        None => request,
    }
}

async fn verify(state: &AuthClient, token: Zeroizing<String>) -> Result<Link, AuthError> {
    if token.is_empty() || token.len() > 4096 || token.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(AuthError::ValidationFailed);
    }
    let value = api(state.http.get(format!("{API}/account/status"))
        .header("Authorization", format!("OAuth {}", token.as_str()))).await?;
    let account = &value["account"];
    let uid = numeric_id(&account["uid"]).ok_or(AuthError::UnexpectedResponse)?;
    let login = label(&account["login"], 128).unwrap_or_else(|| uid.clone());
    Ok(Link { token, uid, login })
}

fn oauth_config() -> Option<(String, Zeroizing<String>)> {
    let id = std::env::var("MEOWWAVE_YANDEX_CLIENT_ID").ok()?;
    let secret = Zeroizing::new(std::env::var("MEOWWAVE_YANDEX_CLIENT_SECRET").ok()?);
    (!id.is_empty() && !secret.is_empty()).then_some((id, secret))
}

async fn oauth(state: &AuthClient, path: &str, values: &[(&str, &str)]) -> Result<Value, AuthError> {
    let encoded = {
        let mut serializer = url::form_urlencoded::Serializer::new(String::new());
        serializer.extend_pairs(values.iter().copied());
        Zeroizing::new(serializer.finish())
    };
    body(state.http.post(format!("{OAUTH}/{path}"))
        .header("Content-Type", "application/x-www-form-urlencoded")
        .body(encoded.to_string())).await
}

async fn collections(state: &AuthClient, link: &Link) -> Result<Vec<Collection>, AuthError> {
    let result = api(request(state, &format!("users/{}/playlists/list", link.uid), Some(link))).await?;
    let rows = result.as_array().ok_or(AuthError::UnexpectedResponse)?;
    let mut collections = vec![
        Collection { id: "likes".into(), title: "Мне нравится".into(), count: None },
        Collection { id: "wave".into(), title: "Моя волна".into(), count: None },
    ];
    for row in rows.iter().take(1000) {
        let Some(id) = numeric_id(&row["kind"]) else { continue };
        if id == "3" { continue; }
        if let Some(title) = label(&row["title"], 300) {
            collections.push(Collection { id, title, count: row["trackCount"].as_u64() });
        }
    }
    Ok(collections)
}

async fn read_tracks(state: &AuthClient, rows: &[Value], link: Option<&Link>) -> Result<Vec<Track>, AuthError> {
    if rows.len() > MAX_TRACKS {
        return Err(AuthError::SnapshotTooLarge);
    }
    // Playlist rows may contain full tracks; liked rows normally contain only IDs.
    let mut output = Vec::new();
    for group in rows.chunks(100) {
        let ids: Vec<_> = group.iter().filter(|row| track(&row["track"]).is_none())
            .filter_map(|row| numeric_id(&row["id"]).or_else(|| numeric_id(&row["trackId"])))
            .collect();
        let mut fetched = std::collections::HashMap::new();
        if !ids.is_empty() {
            let req = request(state, "tracks", link).query(&[("track-ids", ids.join(","))]);
            let result = api(req).await?;
            for row in result.as_array().ok_or(AuthError::UnexpectedResponse)? {
                if let Some(track) = track(row) {
                    fetched.insert(track.provider_ref.clone(), track);
                }
            }
        }
        for row in group {
            let item = track(&row["track"]).or_else(|| {
                let id = numeric_id(&row["id"]).or_else(|| numeric_id(&row["trackId"]))?;
                fetched.get(&format!("yandex:{id}")).cloned()
            });
            if let Some(item) = item {
                output.push(item);
            }
        }
    }
    Ok(output)
}

async fn playlist(state: &AuthClient, owner: &str, kind: &str, link: Option<&Link>) -> Result<Value, AuthError> {
    let result = api(request(state, &format!("users/{owner}/playlists/{kind}"), link)).await?;
    let title = label(&result["title"], 300).ok_or(AuthError::UnexpectedResponse)?;
    let rows = result["tracks"].as_array().ok_or(AuthError::UnexpectedResponse)?;
    let tracks = read_tracks(state, rows, link).await?;
    Ok(json!({"title":title,"tracks":tracks,"omitted":rows.len()-tracks.len()}))
}

#[tauri::command]
pub(crate) async fn yandex_music(state: State<'_, AuthClient>, action: YandexAction) -> Result<Value, AuthError> {
    let current = state.session.lock().await;
    let session = current.as_ref().filter(|s| matches!(s.user.status, Status::Active) && !s.access.is_empty())
        .ok_or(AuthError::AuthSessionExpired)?;
    let owner = Owner::new(session);
    let mut yandex = state.yandex.lock().await;
    if yandex.owner.as_ref() != Some(&owner) {
        *yandex = YandexState { owner: Some(owner.clone()), link: if matches!(&action, YandexAction::Disconnect) { None } else { storage::load(&state.data_root, &owner)? }, pending: None };
    }
    // Do not keep the MeowWave session locked during provider network requests.
    drop(current);
    let result = match action {
        YandexAction::Status => Ok(json!({
            "login": yandex.link.as_ref().map(|link| &link.login),
            "device_login": oauth_config().is_some(),
            "remember_supported": cfg!(windows)
        })),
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
            let device = Uuid::new_v4().to_string();
            let result = oauth(&state, "device/code", &[("client_id", &id), ("device_id", &device), ("device_name", "MeowWave")]).await?;
            let code = result["device_code"].as_str().ok_or(AuthError::UnexpectedResponse)?;
            let user_code = label(&result["user_code"], 64).ok_or(AuthError::UnexpectedResponse)?;
            let expires = result["expires_in"].as_u64().unwrap_or(300).clamp(1, 1800);
            let interval = Duration::from_secs(result["interval"].as_u64().unwrap_or(5).clamp(1, 60));
            let now = Instant::now();
            yandex.pending = Some(Pending { code: Zeroizing::new(code.to_owned()), expires: now + Duration::from_secs(expires), next_poll: now + interval, interval, remember });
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
                return Ok(json!({"pending":true}));
            }
            pending.next_poll = now + pending.interval;
            let response = oauth(&state, "token", &[("grant_type", "device_code"), ("code", pending.code.as_str()), ("client_id", &id), ("client_secret", secret.as_str())]).await?;
            if let Some(token) = response["access_token"].as_str() {
                let remember = pending.remember;
                let link = verify(&state, Zeroizing::new(token.to_owned())).await?;
                storage::update(&state.data_root, &owner, remember.then_some(&link))?;
                let result = json!({"login":link.login});
                yandex.link = Some(link);
                yandex.pending = None;
                Ok(result)
            } else if matches!(response["error"].as_str(), Some("authorization_pending" | "slow_down")) {
                if response["error"] == "slow_down" {
                    pending.interval += Duration::from_secs(5);
                    pending.next_poll = Instant::now() + pending.interval;
                }
                Ok(json!({"pending":true}))
            } else {
                yandex.pending = None;
                Err(AuthError::YandexUnauthorized)
            }
        }
        YandexAction::Collections => {
            let link = yandex.link.as_ref().ok_or(AuthError::YandexUnauthorized)?;
            Ok(json!({"collections":collections(&state, link).await?}))
        }
        YandexAction::Saved { collection_kind: kind } => {
            let link = yandex.link.as_ref().ok_or(AuthError::YandexUnauthorized)?;
            let suffix = match &kind {
                SavedKind::Albums => "albums",
                SavedKind::Artists => "artists",
            };
            let data = api(request(&state, &format!("users/{}/likes/{suffix}", link.uid), Some(link))).await?;
            let total = data.as_array().ok_or(AuthError::UnexpectedResponse)?.len();
            if total > MAX_TRACKS { return Err(AuthError::SnapshotTooLarge); }
            let items = saved_items(&data, &kind).ok_or(AuthError::UnexpectedResponse)?;
            Ok(json!({"items":items, "omitted":total-items.len()}))
        }
        YandexAction::Tracks { collection_id } => {
            let link = yandex.link.as_ref().ok_or(AuthError::YandexUnauthorized)?;
            if collection_id == "likes" {
                let result = api(request(&state, &format!("users/{}/likes/tracks", link.uid), Some(link))).await?;
                let rows = result["library"]["tracks"].as_array().ok_or(AuthError::UnexpectedResponse)?;
                let tracks = read_tracks(&state, rows, Some(link)).await?;
                Ok(json!({"title":"Мне нравится","tracks":tracks,"omitted":rows.len()-tracks.len()}))
            } else if collection_id == "wave" {
                let data = api(request(&state, "rotor/station/user:onyourwave/tracks", Some(link))
                    .query(&[("settings2", "true")])).await?;
                let rows = data["sequence"].as_array().ok_or(AuthError::UnexpectedResponse)?;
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
        Owner::new(session) == owner && matches!(session.user.status, Status::Active)
            && !session.access.is_empty()
    }) {
        return Err(AuthError::AuthSessionExpired);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_known_https_playlist_links_are_accepted() {
        assert_eq!(public_playlist("https://music.yandex.ru/users/test/playlists/3"), Some(("test".into(), "3".into())));
        for url in ["https://music.yandex.ru.evil/users/test/playlists/3", "http://music.yandex.ru/users/test/playlists/3", "https://music.yandex.ru/users/test/playlists/../3", "https://music.yandex.ru/users/test/playlists/abc"] {
            assert!(public_playlist(url).is_none());
        }
    }

    #[test]
    fn saved_entities_keep_external_identity_and_deduplicate() {
        let data = json!([{"album":{"id":12,"title":"Album","artists":[{"name":"Artist"}]}},{"album":{"id":12,"title":"Album"}},{"album":{"id":"bad","title":"Invalid"}}]);
        let albums = saved_items(&data, &SavedKind::Albums).unwrap();
        assert_eq!(albums.len(), 1);
        assert_eq!(albums[0].artist.as_deref(), Some("Artist"));
        assert_eq!(albums[0].id, "12");
    }

    #[test]
    fn keeps_credits_version_and_external_identity() {
        let item = track(&json!({"id":123,"title":"Песня","version":"Live","artists":[{"name":"А"},{"name":"Б"}],"durationMs":123456,"available":false})).unwrap();
        assert_eq!(item.provider_ref, "yandex:123");
        assert_eq!(item.title, "Песня (Live)");
        assert_eq!(item.artists, ["А", "Б"]);
        assert!(!item.available);
        assert!(track(&json!({"id":1,"title":"Podcast","type":"podcast","artists":[{"name":"A"}]})).is_none());
    }
}

//! SoundCloud search uses public playable tracks and the official embedded player.
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};

use reqwest::{header, redirect::Policy, Client, StatusCode, Url};
use serde::{Deserialize, Serialize};
use tauri::State;
use zeroize::Zeroizing;

use super::DiscoveryService;
use crate::auth::{catalog::external::profile_scope, AuthClient};

const RESULT_LIMIT: usize = 10;
const RESPONSE_LIMIT: usize = 512 * 1024;

#[derive(Debug, Clone, Copy, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub(crate) enum SoundCloudError {
    NotConfigured,
    Unauthorized,
    RateLimited,
    Timeout,
    Unavailable,
    InvalidQuery,
    Busy,
    AuthRequired,
}

#[derive(Deserialize)]
struct Collection {
    collection: Vec<Track>,
}

#[derive(Deserialize)]
struct Track {
    title: Option<String>,
    permalink_url: Option<String>,
    access: Option<String>,
    sharing: Option<String>,
    duration: Option<u64>,
    user: Option<Uploader>,
}

#[derive(Deserialize)]
struct Uploader {
    username: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct SoundCloudTrack {
    title: String,
    uploader: String,
    permalink: String,
    duration_ms: Option<u64>,
}

fn search_url(query: &str) -> Result<Url, SoundCloudError> {
    let mut url = Url::parse("https://api.soundcloud.com/tracks")
        .map_err(|_| SoundCloudError::Unavailable)?;
    url.query_pairs_mut()
        .append_pair("q", query)
        .append_pair("access", "playable")
        .append_pair("limit", "10")
        .append_pair("linked_partitioning", "true");
    Ok(url)
}

fn permalink(value: &str) -> Option<String> {
    if value.len() > 512 {
        return None;
    }
    let url = Url::parse(value).ok()?;
    if url.scheme() != "https"
        || url.host_str() != Some("soundcloud.com")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let segments = url.path_segments()?.collect::<Vec<_>>();
    if segments.len() != 2
        || segments.iter().any(|segment| {
            segment.is_empty()
                || !segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
        })
        || matches!(segments[1], "sets" | "likes" | "tracks" | "reposts")
    {
        return None;
    }
    Some(url.to_string())
}

fn label(value: Option<String>, max: usize) -> Option<String> {
    let label = value?
        .trim()
        .chars()
        .filter(|ch| !ch.is_control())
        .take(max)
        .collect::<String>();
    (!label.trim().is_empty()).then_some(label)
}

fn parse(bytes: &[u8]) -> Result<Vec<SoundCloudTrack>, SoundCloudError> {
    let page: Collection =
        serde_json::from_slice(bytes).map_err(|_| SoundCloudError::Unavailable)?;
    let mut seen = HashSet::new();
    Ok(page
        .collection
        .into_iter()
        .filter_map(|track| {
            if track.access.as_deref() != Some("playable")
                || track.sharing.as_deref().is_some_and(|value| value != "public")
            {
                return None;
            }
            let permalink = permalink(&track.permalink_url?)?;
            let title = label(track.title, 300)?;
            let uploader = label(track.user?.username, 128)?;
            if !seen.insert(permalink.clone()) {
                return None;
            }
            Some(SoundCloudTrack {
                title,
                uploader,
                permalink,
                duration_ms: track.duration.filter(|duration| *duration > 0),
            })
        })
        .take(RESULT_LIMIT)
        .collect())
}

fn transport(error: reqwest::Error) -> SoundCloudError {
    if error.is_timeout() {
        SoundCloudError::Timeout
    } else {
        SoundCloudError::Unavailable
    }
}

fn token() -> Result<header::HeaderValue, SoundCloudError> {
    let value = Zeroizing::new(
        std::env::var("MEOWWAVE_SOUNDCLOUD_ACCESS_TOKEN")
            .map_err(|_| SoundCloudError::NotConfigured)?,
    );
    if value.trim().is_empty() || value.len() > 4096 {
        return Err(SoundCloudError::NotConfigured);
    }
    let text = Zeroizing::new(format!("OAuth {}", value.trim()));
    let mut header =
        header::HeaderValue::from_str(&text).map_err(|_| SoundCloudError::NotConfigured)?;
    header.set_sensitive(true);
    Ok(header)
}

async fn request(
    query: &str,
    token: header::HeaderValue,
) -> Result<Vec<SoundCloudTrack>, SoundCloudError> {
    let client = Client::builder()
        .timeout(Duration::from_secs(15))
        .redirect(Policy::none())
        .build()
        .map_err(transport)?;
    let mut response = client
        .get(search_url(query)?)
        .header(header::AUTHORIZATION, token)
        .header(header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(transport)?;
    match response.status() {
        StatusCode::OK => {}
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
            return Err(SoundCloudError::Unauthorized);
        }
        StatusCode::TOO_MANY_REQUESTS => return Err(SoundCloudError::RateLimited),
        _ => return Err(SoundCloudError::Unavailable),
    }
    if response
        .content_length()
        .is_some_and(|length| length > RESPONSE_LIMIT as u64)
    {
        return Err(SoundCloudError::Unavailable);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(transport)? {
        if chunk.len() > RESPONSE_LIMIT - bytes.len() {
            return Err(SoundCloudError::Unavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    parse(&bytes)
}

#[tauri::command]
pub(crate) async fn search_soundcloud(
    discovery: State<'_, DiscoveryService>,
    auth: State<'_, AuthClient>,
    query: String,
) -> Result<Vec<SoundCloudTrack>, SoundCloudError> {
    let query = query.trim();
    if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
        return Err(SoundCloudError::InvalidQuery);
    }
    let scope = profile_scope(&auth)
        .await
        .map_err(|_| SoundCloudError::AuthRequired)?;
    let token = token()?;
    let _search = discovery
        .search
        .try_lock()
        .map_err(|_| SoundCloudError::Busy)?;
    {
        let mut next = discovery.soundcloud_next.lock().await;
        if next.is_some_and(|deadline| Instant::now() < deadline) {
            return Err(SoundCloudError::RateLimited);
        }
        *next = Some(Instant::now() + Duration::from_secs(2));
    }
    let result = request(query, token).await;
    if matches!(&result, Err(SoundCloudError::RateLimited)) {
        *discovery.soundcloud_next.lock().await = Some(Instant::now() + Duration::from_secs(60));
    }
    if profile_scope(&auth)
        .await
        .map_err(|_| SoundCloudError::AuthRequired)?
        != scope
    {
        return Err(SoundCloudError::AuthRequired);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn public_search_query_is_encoded() {
        let url = search_url("тест & access=blocked#x").unwrap();
        let pairs = url.query_pairs().collect::<Vec<_>>();
        assert_eq!(url.host_str(), Some("api.soundcloud.com"));
        assert_eq!(pairs.len(), 4);
        assert_eq!(pairs[0].1, "тест & access=blocked#x");
        assert_eq!(pairs[1].1, "playable");
    }

    #[test]
    fn keeps_only_distinct_public_playable_tracks_with_safe_urls() {
        let bytes = br#"{"collection":[
          {"title":"Song","permalink_url":"https://soundcloud.com/artist/song","access":"playable","sharing":"public","duration":120000,"user":{"username":"Uploader"}},
          {"title":"Duplicate","permalink_url":"https://soundcloud.com/artist/song","access":"playable","user":{"username":"Uploader"}},
          {"title":"Preview","permalink_url":"https://soundcloud.com/artist/preview","access":"preview","user":{"username":"Uploader"}},
          {"title":"Private","permalink_url":"https://soundcloud.com/artist/private","access":"playable","sharing":"private","user":{"username":"Uploader"}},
          {"title":"Other host","permalink_url":"https://soundcloud.com.evil.test/artist/song","access":"playable","user":{"username":"Uploader"}},
          {"title":"Token","permalink_url":"https://soundcloud.com/artist/song?secret_token=foo","access":"playable","user":{"username":"Uploader"}}
        ]}"#;
        let tracks = parse(bytes).unwrap();
        assert_eq!(tracks.len(), 1);
        assert_eq!(tracks[0].title, "Song");
        assert_eq!(tracks[0].uploader, "Uploader");
        assert_eq!(tracks[0].duration_ms, Some(120_000));
        assert!(permalink("https://soundcloud.com/user/sets/album").is_none());
        assert!(permalink("https://user@soundcloud.com/a/b").is_none());
        assert!(permalink("http://soundcloud.com/a/b").is_none());
        assert!(parse(b"invalid").is_err());
    }
}

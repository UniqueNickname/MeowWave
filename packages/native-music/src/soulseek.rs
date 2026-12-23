//! Soulseek download-only adapter using the local slskd 0.26 REST API.
//! Peer names and remote paths never become published catalogue descriptors.
use crate::{ExternalTrack, MusicError, PreparedAudio};
use reqwest::{Client, RequestBuilder, Url};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::json;
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

mod candidates;
#[cfg(test)]
mod tests;
mod transfer;

const LIMIT: usize = 2 * 1024 * 1024;
const MAX_AUDIO: u64 = 512 * 1024 * 1024;
const POLL: Duration = Duration::from_millis(500);

struct Config {
    base: Url,
    key: reqwest::header::HeaderValue,
    downloads: PathBuf,
}

impl Config {
    fn from_env() -> Result<Self, MusicError> {
        let base = std::env::var("MEOWWAVE_SOULSEEK_URL")
            .unwrap_or_else(|_| "http://127.0.0.1:5030".into());
        let key = std::env::var("MEOWWAVE_SOULSEEK_API_KEY")
            .map_err(|_| MusicError::ProviderAuthenticationRequired)?;
        let downloads = std::env::var_os("MEOWWAVE_SOULSEEK_DOWNLOAD_DIR")
            .ok_or(MusicError::ProviderUnavailable)?;
        Self::new(&base, &key, PathBuf::from(downloads))
    }

    fn new(base: &str, key: &str, downloads: PathBuf) -> Result<Self, MusicError> {
        let base = Url::parse(base).map_err(|_| MusicError::ProviderUnavailable)?;
        let local = matches!(base.host_str(), Some("127.0.0.1" | "[::1]"));
        if !local
            || base.scheme() != "http"
            || !base.username().is_empty()
            || base.password().is_some()
            || base.query().is_some()
            || base.fragment().is_some()
            || base.path() != "/"
            || base.port().is_none()
            || !downloads.is_absolute()
        {
            return Err(MusicError::ProviderUnavailable);
        }
        let meta =
            std::fs::symlink_metadata(&downloads).map_err(|_| MusicError::ProviderUnavailable)?;
        if !meta.is_dir() || meta.file_type().is_symlink() {
            return Err(MusicError::ProviderUnavailable);
        }
        let downloads = downloads
            .canonicalize()
            .map_err(|_| MusicError::ProviderUnavailable)?;
        if !(16..=255).contains(&key.len()) || !key.is_ascii() {
            return Err(MusicError::ProviderAuthenticationRequired);
        }
        let mut key = reqwest::header::HeaderValue::from_str(key)
            .map_err(|_| MusicError::ProviderAuthenticationRequired)?;
        key.set_sensitive(true);
        Ok(Self {
            base,
            key,
            downloads,
        })
    }

    fn request(
        &self,
        client: &Client,
        method: reqwest::Method,
        path: &[&str],
    ) -> Result<RequestBuilder, MusicError> {
        let mut url = self.base.clone();
        url.path_segments_mut()
            .map_err(|_| MusicError::ProviderUnavailable)?
            .pop_if_empty()
            .extend(["api", "v0"])
            .extend(path);
        Ok(client
            .request(method, url)
            .header("X-API-Key", self.key.clone()))
    }
}

fn client() -> Result<Client, MusicError> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(2))
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|_| MusicError::ProviderUnavailable)
}

fn run<T>(task: impl std::future::Future<Output = Result<T, MusicError>>) -> Result<T, MusicError> {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .map_err(|_| MusicError::ProviderFailed)?
        .block_on(task)
}

async fn read_json<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, MusicError> {
    let mut response = crate::transport::send(request).await.map_err(|error| {
        if error.is_timeout() {
            MusicError::ProviderTimeout
        } else {
            MusicError::ProviderUnavailable
        }
    })?;
    match response.status().as_u16() {
        401 | 403 => return Err(MusicError::ProviderAuthenticationRequired),
        404 => return Err(MusicError::ProviderUnavailable),
        200..=299 => (),
        _ => return Err(MusicError::ProviderFailed),
    }
    if response
        .content_length()
        .is_some_and(|size| size > LIMIT as u64)
    {
        return Err(MusicError::ProviderFailed);
    }
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| MusicError::ProviderFailed)?
    {
        if body.len().saturating_add(chunk.len()) > LIMIT {
            return Err(MusicError::ProviderFailed);
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| MusicError::ProviderFailed)
}

async fn remove(config: &Config, client: &Client, path: &[&str]) {
    if let Ok(request) = config.request(client, reqwest::Method::DELETE, path) {
        let _ = crate::transport::send(request).await;
    }
}

fn uuid(value: &str) -> bool {
    value.len() == 36
        && value.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Search {
    id: String,
    #[serde(default)]
    is_complete: bool,
}

async fn search_inner(
    config: &Config,
    client: &Client,
    query: &str,
    current: &impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    use reqwest::Method;
    let created: Search = read_json(config.request(client, Method::POST, &["searches"])?.json(
        &json!({"searchText":query, "searchTimeout":7, "responseLimit":80, "fileLimit":400,
            "maximumPeerQueueLength":100, "filterResponses":true}),
    ))
    .await?;
    if !uuid(&created.id) {
        return Err(MusicError::ProviderFailed);
    }
    let id = created.id;
    let deadline = Instant::now() + Duration::from_secs(20);
    let result = async {
        let mut complete = created.is_complete;
        while !complete && Instant::now() < deadline {
            if !current() {
                return Err(MusicError::ProviderFailed);
            }
            tokio::time::sleep(POLL).await;
            let search: Search =
                read_json(config.request(client, Method::GET, &["searches", &id])?).await?;
            if search.id != id {
                return Err(MusicError::ProviderFailed);
            }
            complete = search.is_complete;
        }
        if !current() {
            return Err(MusicError::ProviderFailed);
        }
        // Bounded search may have useful partial responses even on timeout.
        let responses: Vec<candidates::Peer> =
            read_json(config.request(client, Method::GET, &["searches", &id, "responses"])?)
                .await?;
        Ok(candidates::collect(responses))
    }
    .await;
    remove(config, client, &["searches", &id]).await;
    result
}

pub(super) fn search(
    query: &str,
    current: impl Fn() -> bool,
) -> Result<Vec<ExternalTrack>, MusicError> {
    let query = query.trim();
    if query.is_empty() || query.chars().count() > 200 || query.chars().any(char::is_control) {
        return Err(MusicError::InvalidQuery);
    }
    if !current() {
        return Err(MusicError::ProviderFailed);
    }
    let config = Config::from_env()?;
    let client = client()?;
    run(search_inner(&config, &client, query, &current))
}

pub(super) fn valid_id(id: &str) -> bool {
    id.len() == 64
        && id
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

pub(super) fn quality(id: &str) -> u64 {
    candidates::get(id).map_or(0, |candidate| candidate.quality)
}

pub(super) fn probe_download(id: &str) -> Result<(), MusicError> {
    Config::from_env()?;
    candidates::get(id)
        .ok_or(MusicError::ProviderUnavailable)
        .map(|_| ())
}

pub(super) fn prepare(
    id: &str,
    directory: &Path,
    progress: impl Fn(u64) -> bool,
) -> Result<PreparedAudio, MusicError> {
    let config = Config::from_env()?;
    let candidate = candidates::get(id).ok_or(MusicError::ProviderUnavailable)?;
    let client = client()?;
    run(transfer::download(
        &config, &client, &candidate, directory, &progress,
    ))
}

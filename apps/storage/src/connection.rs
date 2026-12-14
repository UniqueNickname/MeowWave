//! Native connection to Server. Credentials are never passed to a webview,
//! command-line argument, URL, or log. The operator controls the private root.
use std::{fs, io::Write, time::Duration};

use reqwest::{Client, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::json;
use zeroize::Zeroizing;

use super::{check_optional, Result, Storage};

const MAX_CONTROL_BODY: usize = 8192;
const HEARTBEAT_INTERVAL: Duration = Duration::from_secs(15);

#[derive(Serialize, Deserialize)]
pub(super) struct Credentials {
    pub(super) node_id: String,
    pub(super) server: String,
    pub(super) credential: String,
    pub(super) generation: i64,
    pub(super) read_public_key: String,
}

impl Drop for Credentials {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.credential.zeroize();
    }
}

#[derive(Deserialize)]
struct Paired {
    credential: String,
    generation: i64,
    read_public_key: String,
}

#[derive(Deserialize)]
pub struct Policy {
    pub auto_fill_enabled: bool,
    pub revision: i64,
    pub disk_budget_bytes: u64,
    pub max_concurrent_jobs: u32,
}

fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(super) fn server_origin(value: &str) -> Result<Url> {
    let url = Url::parse(value).map_err(|_| "invalid Server origin")?;
    if url.host_str().is_none()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.path() != "/"
        || url.query().is_some()
        || url.fragment().is_some()
        || !(url.scheme() == "https"
            || (url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]"))))
    {
        return Err("Server origin must be HTTPS or loopback HTTP".into());
    }
    Ok(url)
}

pub(super) fn client() -> Result<Client> {
    Ok(Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(8))
        .build()?)
}

pub(super) async fn decode<T: DeserializeOwned>(mut response: Response) -> Result<T> {
    let mut body = Zeroizing::new(Vec::new());
    while let Some(chunk) = response.chunk().await.map_err(|_| "Server read failed")? {
        if body.len().saturating_add(chunk.len()) > MAX_CONTROL_BODY {
            return Err("Server control response exceeds limit".into());
        }
        body.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&body).map_err(|_| "invalid Server control response".into())
}

impl Storage {
    pub async fn pair(&self, origin: &str, token: &str) -> Result<()> {
        let server = server_origin(origin)?;
        if !valid_token(token) {
            return Err("invalid pairing token".into());
        }
        let response = client()?
            .post(server.join("/v1/storage/pair")?)
            .json(&json!({"node_id": self.node_id(), "token": token}))
            .send()
            .await
            .map_err(|_| "Server pairing request failed")?;
        if !response.status().is_success() {
            return Err(format!("Server rejected pairing ({})", response.status()).into());
        }
        let paired: Paired = decode(response).await?;
        let credentials = Credentials {
            node_id: self.node_id().to_owned(),
            server: server.to_string(),
            credential: paired.credential,
            generation: paired.generation,
            read_public_key: paired.read_public_key,
        };
        if !valid_token(&credentials.credential)
            || credentials.generation <= 0
            || super::delivery::public_key(&credentials.read_public_key).is_none()
        {
            return Err("invalid pairing response".into());
        }
        let path = self.root.join("node-credential.json");
        check_optional(&path)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.root)?;
        let data = Zeroizing::new(serde_json::to_vec(&credentials)?);
        file.write_all(&data)?;
        file.as_file().sync_all()?;
        file.persist(path)?;
        #[cfg(unix)]
        fs::File::open(&self.root)?.sync_all()?;
        Ok(())
    }

    pub(super) fn read_credentials(&self) -> Result<Credentials> {
        let path = self.root.join("node-credential.json");
        check_optional(&path)?;
        if fs::metadata(&path)?.len() > MAX_CONTROL_BODY as u64 {
            return Err("invalid credential file size".into());
        }
        let data = Zeroizing::new(fs::read(path)?);
        let credentials: Credentials = serde_json::from_slice(&data)?;
        if credentials.node_id != self.node_id()
            || credentials.generation <= 0
            || !valid_token(&credentials.credential)
            || super::delivery::public_key(&credentials.read_public_key).is_none()
        {
            return Err("invalid node credentials".into());
        }
        server_origin(&credentials.server)?;
        Ok(credentials)
    }

    pub(super) async fn heartbeat(
        &self,
        client: &Client,
        credentials: &Credentials,
    ) -> Result<Option<Policy>> {
        let endpoint = server_origin(&credentials.server)?.join("/v1/storage/heartbeat")?;
        let total = fs2::total_space(&self.root).map_err(|_| "disk query failed")?;
        let free = fs2::available_space(&self.root).map_err(|_| "disk query failed")?;
        let response = client
            .post(endpoint)
            .bearer_auth(&credentials.credential)
            .json(&json!({
                "generation": credentials.generation,
                "disk_total_bytes": total,
                "disk_free_bytes": free.min(total),
            }))
            .send()
            .await
            .map_err(|_| "Server heartbeat failed")?;
        if matches!(
            response.status(),
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN
        ) {
            return Ok(None);
        }
        if !response.status().is_success() {
            return Err("Server heartbeat unavailable".into());
        }
        let policy: Policy = decode(response).await?;
        if policy.revision <= 0
            || policy.disk_budget_bytes == 0
            || !(1..=16).contains(&policy.max_concurrent_jobs)
        {
            return Err("invalid Storage policy".into());
        }
        Ok(Some(policy))
    }

    pub async fn run_heartbeat(&self) -> Result<()> {
        let credentials = self.read_credentials()?;
        let client = client()?;
        let mut delay = Duration::from_secs(1);
        let mut online = false;
        let mut policy_revision = None;
        let mut cursor = 0;
        let mut inventory = super::inventory::Inventory::default();
        let mut deletion = super::deletion::Deletion::default();
        let lyrics = meowwave_native_music::lyrics::service::LyricsService::new().ok();
        loop {
            let heartbeat = self.heartbeat(&client, &credentials);
            let result = tokio::select! {
                result = heartbeat => result,
                signal = tokio::signal::ctrl_c() => {
                    signal?;
                    return Ok(());
                }
            };
            let wait = match result {
                Ok(Some(policy)) => {
                    if policy_revision != Some(policy.revision) {
                        println!("Storage auto-fill policy: {}", policy.auto_fill_enabled);
                        policy_revision = Some(policy.revision);
                    }
                    if !online {
                        println!("Storage node connected");
                    }
                    online = true;
                    delay = Duration::from_secs(1);
                    if let Ok(_writer) = self.write_slot.try_acquire() {
                        if deletion.step(self, &client, &credentials).await.is_err() {
                            eprintln!("Storage deletion temporarily unavailable");
                        }
                        if inventory.step(self, &client, &credentials).await.is_err() {
                            eprintln!("Storage inventory temporarily unavailable");
                        }
                    }
                    // One bounded job per heartbeat; manual batches also work with auto-fill off.
                    tokio::select! {
                        result = async {
                            let (audio, text) = tokio::join!(
                                self.work_once(&client, &credentials, &policy, &mut cursor),
                                async {
                                    if let Some(service) = lyrics.as_ref() {
                                        self.lyrics_step(&client, &credentials, service).await
                                    } else {
                                        Ok(())
                                    }
                                },
                            );
                            if text.is_err() {
                                eprintln!("Storage lyrics temporarily unavailable");
                            }
                            audio
                        } => {
                            if result.is_err() {
                                eprintln!("Storage worker temporarily unavailable");
                            }
                        }
                        signal = tokio::signal::ctrl_c() => {
                            signal?;
                            return Ok(());
                        }
                    }
                    HEARTBEAT_INTERVAL
                }
                Ok(None) => return Err("Storage credential rejected; pair again".into()),
                Err(_) => {
                    if online {
                        eprintln!("Storage node disconnected; reconnecting");
                    }
                    online = false;
                    let wait = delay;
                    delay = (delay * 2).min(Duration::from_secs(30));
                    wait
                }
            };
            tokio::select! {
                () = tokio::time::sleep(wait) => {},
                signal = tokio::signal::ctrl_c() => {
                    signal?;
                    return Ok(());
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn server_origin_rejects_credentials_and_cleartext_remote_hosts() {
        assert!(server_origin("https://storage.example").is_ok());
        assert!(server_origin("http://127.0.0.1:8080").is_ok());
        for value in [
            "http://storage.example",
            "https://user:pass@storage.example",
            "https://storage.example/path",
            "https://storage.example?secret=1",
            "https://storage.example/#fragment",
        ] {
            assert!(server_origin(value).is_err());
        }
    }
}

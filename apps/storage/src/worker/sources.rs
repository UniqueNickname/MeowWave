use std::{
    fs::{self, File},
    io::{Read, Write},
    path::{Component, Path},
    time::Duration,
};

use reqwest::{Client, Url};
use serde::Deserialize;
use tempfile::NamedTempFile;

use super::{
    super::{hash_file, safe_metadata, valid_digest, Result},
    Target,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Manifest {
    pub(super) entries: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Entry {
    provider: Option<String>,
    external_key: Option<String>,
    release_id: Option<String>,
    file: Option<String>,
    url: Option<String>,
    pub(super) sha256: String,
    pub(super) permission: String,
}

fn single_filename(value: &str) -> bool {
    let mut components = Path::new(value).components();
    matches!(components.next(), Some(Component::Normal(_)))
        && components.next().is_none()
        && !value.contains(['/', '\\', ':'])
}

fn approved_url(value: &str) -> Option<Url> {
    let url = Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str().is_some()
        && url.username().is_empty()
        && url.password().is_none()
        && url.query().is_none()
        && url.fragment().is_none()
        && url.port_or_known_default() == Some(443))
    .then_some(url)
}

impl Entry {
    fn valid(&self) -> bool {
        let audio = self
            .provider
            .as_ref()
            .is_some_and(|value| !value.is_empty())
            && self
                .external_key
                .as_ref()
                .is_some_and(|value| !value.is_empty())
            && self.release_id.is_none();
        let artwork = self.provider.is_none()
            && self.external_key.is_none()
            && self
                .release_id
                .as_ref()
                .is_some_and(|value| !value.is_empty());
        (audio || artwork)
            && match (&self.file, &self.url) {
                (Some(file), None) => single_filename(file),
                (None, Some(url)) => approved_url(url).is_some(),
                _ => false,
            }
            && valid_digest(&self.sha256)
            && (1..=512).contains(&self.permission.len())
            && !self.permission.trim().is_empty()
            && !self.permission.chars().any(char::is_control)
    }

    pub(super) async fn obtain(&self, root: &Path, limit: u64) -> Result<NamedTempFile> {
        let mut temporary = NamedTempFile::new_in(root.join("temporary"))?;
        if let Some(filename) = &self.file {
            let path = root.join("incoming").join(filename);
            let metadata = safe_metadata(&path)?;
            if !metadata.is_file() || metadata.len() == 0 || metadata.len() > limit {
                return Err("invalid approved source file".into());
            }
            std::io::copy(&mut File::open(path)?.take(limit + 1), &mut temporary)?;
        } else {
            let url = self
                .url
                .as_deref()
                .and_then(approved_url)
                .ok_or("invalid source URL")?;
            // The URL is local operator configuration, not remote catalog data.
            let client = Client::builder()
                .no_proxy()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(3))
                .timeout(Duration::from_secs(12))
                .build()?;
            let mut response = client
                .get(url)
                .send()
                .await
                .map_err(|_| "source unavailable")?;
            if !response.status().is_success()
                || response
                    .content_length()
                    .is_some_and(|length| length > limit)
            {
                return Err("source unavailable".into());
            }
            let mut size = 0_u64;
            while let Some(chunk) = response.chunk().await.map_err(|_| "source read failed")? {
                size = size.saturating_add(chunk.len() as u64);
                if size > limit {
                    return Err("source exceeds limit".into());
                }
                temporary.write_all(&chunk)?;
            }
        }
        temporary.flush()?;
        let (digest, size) = hash_file(&mut temporary.reopen()?)?;
        if digest != self.sha256 || !(1..=limit).contains(&size) {
            return Err("approved source digest mismatch".into());
        }
        Ok(temporary)
    }
}

impl Manifest {
    pub(super) fn load(root: &Path) -> Result<Option<Self>> {
        let path = root.join("sources.json");
        let metadata = match safe_metadata(&path) {
            Ok(metadata) => metadata,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        if !metadata.is_file() || metadata.len() > 256 * 1024 {
            return Err("invalid source manifest".into());
        }
        let manifest: Self = serde_json::from_slice(&fs::read(path)?)?;
        if manifest.entries.len() > 1000 || !manifest.entries.iter().all(Entry::valid) {
            return Err("invalid source manifest".into());
        }
        Ok(Some(manifest))
    }

    pub(super) fn select<'a>(&'a self, target: &Target) -> Option<(&'a Entry, String)> {
        if target.kind == "artwork" {
            let release = target.release_id.as_ref()?;
            return self
                .entries
                .iter()
                .find(|entry| entry.release_id.as_ref() == Some(release))
                .map(|entry| (entry, String::new()));
        }
        for source in &target.sources {
            if let Some(entry) = self.entries.iter().find(|entry| {
                entry.provider.as_ref() == Some(&source.provider)
                    && entry.external_key.as_ref() == Some(&source.external_key)
            }) {
                return Some((entry, source.id.clone()));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_urls_are_restricted() {
        assert!(single_filename("track.m4a"));
        for value in ["../track", "a/b", "a\\b", "C:track", ".", ""] {
            assert!(!single_filename(value));
        }
        assert!(approved_url("https://example.org/music.flac").is_some());
        for value in [
            "http://example.org/a",
            "https://user@example.org/a",
            "https://example.org/a?token=x",
            "https://example.org:8080/a",
        ] {
            assert!(approved_url(value).is_none());
        }
    }
}

//! Read only explicitly selected, locally installed Flacora extension manifests.
//! The application never installs or updates executable packages.
use crate::MusicError;
use reqwest::Url;
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum Quality {
    Cd,
    Hires,
    Best,
}

impl Quality {
    fn rank(&self) -> u64 {
        match self {
            Self::Cd => 1,
            Self::Hires => 2,
            Self::Best => 3,
        }
    }
}

#[derive(Clone, Debug, Deserialize)]
struct Choice {
    value: String,
    audio_quality: Option<Quality>,
    #[serde(default)]
    allow_lower_quality: bool,
}
#[derive(Clone, Debug, Deserialize)]
struct OptionSpec {
    choices: Vec<Choice>,
    default: Option<String>,
    args: Vec<String>,
}

#[derive(Clone, Debug, Deserialize)]
struct Manifest {
    id: String,
    package_format: u32,
    #[serde(default = "downloader")]
    kind: String,
    #[serde(default)]
    catalog: bool,
    #[serde(default)]
    browser: bool,
    executable: BTreeMap<String, String>,
    #[serde(default)]
    hosts: Vec<String>,
    args: Vec<String>,
    #[serde(default)]
    requires: Vec<String>,
    audio_quality: Option<Quality>,
    #[serde(default)]
    quality_by_service: BTreeMap<String, Quality>,
    #[serde(default)]
    options: Vec<OptionSpec>,
    #[serde(default)]
    env: BTreeMap<String, String>,
}

fn downloader() -> String {
    "downloader".into()
}
fn platform() -> &'static str {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => "windows-x64",
        ("windows", "aarch64") => "windows-arm64",
        ("linux", "x86_64") => "linux-x64",
        ("linux", "aarch64") => "linux-arm64",
        ("macos", "x86_64") => "macos-x64",
        ("macos", "aarch64") => "macos-arm64",
        _ => "",
    }
}
fn bad() -> MusicError {
    MusicError::ProviderUnavailable
}
fn component(value: &str) -> bool {
    !value.is_empty()
        && value.len() <= 96
        && value
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        && !matches!(value, "." | "..")
}
// Flacora packages may place platform binaries under bin/<platform>.
// Validate every forward-slash component before joining, then canonicalize
// below to reject symlinks that escape the explicitly selected extension.
fn executable_path(value: &str) -> bool {
    value.len() <= 512
        && value
            .split('/')
            .all(|part| component(part) && !part.ends_with('.'))
        && (!cfg!(windows) || value.to_ascii_lowercase().ends_with(".exe"))
}
fn checked_path(root: &Path, path: &Path) -> Result<PathBuf, MusicError> {
    let canonical = path.canonicalize().map_err(|_| bad())?;
    if !canonical.starts_with(root) {
        return Err(bad());
    }
    Ok(canonical)
}

#[derive(Clone)]
pub(super) struct Extension {
    manifest: Manifest,
    pub program: PathBuf,
    pub data: PathBuf,
    home: PathBuf,
}

impl Extension {
    fn load(root: &Path, id: &str) -> Result<Self, MusicError> {
        if !component(id) {
            return Err(bad());
        }
        let folder = checked_path(root, &root.join("extensions").join(id))?;
        let path = checked_path(&folder, &folder.join("extension.json"))?;
        if !path.is_file() || path.metadata().map_err(|_| bad())?.len() > 128 * 1024 {
            return Err(bad());
        }
        let manifest: Manifest =
            serde_json::from_slice(&std::fs::read(path).map_err(|_| bad())?).map_err(|_| bad())?;
        // Browser-based extensions require additional automation runtimes and
        // are intentionally not launched by this native bridge.
        if manifest.id != id
            || manifest.package_format < 3
            || manifest.browser
            || manifest.args.len() > 64
            || manifest.options.len() > 16
            || manifest.env.len() > 16
        {
            return Err(bad());
        }
        let exe = manifest.executable.get(platform()).ok_or_else(bad)?;
        if !executable_path(exe) {
            return Err(bad());
        }
        let program = checked_path(&folder, &folder.join(exe))?;
        if !program.is_file() {
            return Err(bad());
        }
        let data = root.join("data").join(id);
        std::fs::create_dir_all(&data).map_err(|_| bad())?;
        let data = checked_path(root, &data)?;
        Ok(Self {
            manifest,
            program,
            data,
            home: root.to_path_buf(),
        })
    }
    pub fn ffmpeg_home(&self) -> Option<&Path> {
        self.manifest
            .requires
            .iter()
            .any(|r| r == "ffmpeg")
            .then_some(self.home.as_path())
    }
    pub fn id(&self) -> &str {
        &self.manifest.id
    }
    pub fn is_catalog(&self) -> bool {
        self.manifest.catalog
    }
    pub fn is_resolver(&self) -> bool {
        self.manifest.kind == "resolver"
    }
    pub fn is_downloader(&self) -> bool {
        self.manifest.kind == "downloader"
    }
    pub fn accepts(&self, url: &Url) -> bool {
        url.host_str().is_some_and(|host| {
            self.manifest.hosts.iter().any(|domain| {
                host == domain
                    || host
                        .strip_suffix(domain)
                        .is_some_and(|prefix| prefix.ends_with('.'))
            })
        })
    }
    // Use the documented manifest option semantics, preferring a declared
    // lossless quality rather than guessing command-line option values.
    pub fn download_args(&self, url: &Url, output: &Path) -> Option<(u64, Vec<String>)> {
        if !self.is_downloader() || !self.accepts(url) || service_name(url).is_none() {
            return None;
        }
        let output = output.to_str()?;
        if !self.manifest.args.iter().any(|a| a == "{url}")
            || !self.manifest.args.iter().any(|a| a == "{output}")
        {
            return None;
        }
        let mut args = self
            .manifest
            .args
            .iter()
            .map(|a| a.replace("{url}", url.as_str()).replace("{output}", output))
            .collect::<Vec<_>>();
        let mut quality = self
            .manifest
            .audio_quality
            .as_ref()
            .map_or(0, Quality::rank);
        for option in &self.manifest.options {
            let selected = option
                .choices
                .iter()
                .filter(|c| !c.allow_lower_quality && c.audio_quality.is_some())
                .max_by_key(|c| c.audio_quality.as_ref().map_or(0, Quality::rank))
                // Nereus declares its CD FLAC fallback separately from quality.
                // Never allow a generic or lossy fallback.
                .or_else(|| {
                    (self.id() == "nereus" && option.args.iter().any(|a| a == "--fallback"))
                        .then(|| {
                            option
                                .choices
                                .iter()
                                .find(|c| c.allow_lower_quality && c.value == "cd")
                        })
                        .flatten()
                })
                .or_else(|| {
                    option
                        .default
                        .as_ref()
                        .and_then(|v| option.choices.iter().find(|c| &c.value == v))
                })
                .or_else(|| option.choices.first())?;
            if let Some(ref q) = selected.audio_quality {
                quality = q.rank();
            }
            args.extend(
                option
                    .args
                    .iter()
                    .map(|a| a.replace("{value}", &selected.value)),
            );
        }
        if let Some(service) = service_name(url) {
            if let Some((_, q)) = self
                .manifest
                .quality_by_service
                .iter()
                .find(|(name, _)| name.eq_ignore_ascii_case(service))
            {
                quality = q.rank();
            }
        }
        if args.len() > 120
            || args
                .iter()
                .any(|a| a.len() > 4096 || a.contains(['{', '}', '\0']))
        {
            return None;
        }
        Some((quality, args))
    }
    pub fn resolve_args(&self, url: &Url) -> Option<Vec<String>> {
        if !self.is_resolver()
            || !self.accepts(url)
            || !self.manifest.args.iter().any(|a| a == "{url}")
        {
            return None;
        }
        let args: Vec<_> = self
            .manifest
            .args
            .iter()
            .map(|a| a.replace("{url}", url.as_str()))
            .collect();
        args.iter()
            .all(|a| a.len() <= 4096 && !a.contains(['{', '}', '\0']))
            .then_some(args)
    }
    pub fn env(&self) -> Result<Vec<(String, String)>, MusicError> {
        let data = self.data.to_str().ok_or_else(bad)?;
        self.manifest
            .env
            .iter()
            .map(|(k, v)| {
                // Extension packages are explicitly trusted by the operator;
                // never pass MeowWave secrets or environment-injection variables.
                if !k.starts_with("FLACORA_")
                    || !k
                        .bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
                    || matches!(k.as_str(), "FLACORA_EVENTS" | "FLACORA_HOME")
                {
                    return Err(bad());
                }
                let value = v.replace("{data}", data);
                if value.contains(['{', '}', '\0']) || value.len() > 4096 {
                    return Err(bad());
                }
                Ok((k.clone(), value))
            })
            .collect()
    }
}

pub(super) fn service_name(url: &Url) -> Option<&'static str> {
    let host = url.host_str()?;
    let domain =
        |name: &str| host == name || host.strip_suffix(name).is_some_and(|s| s.ends_with('.'));
    if domain("tidal.com") {
        Some("Tidal")
    } else if domain("qobuz.com") {
        Some("Qobuz")
    } else if domain("deezer.com") {
        Some("Deezer")
    } else if [
        "music.amazon.com",
        "music.amazon.co.uk",
        "music.amazon.de",
        "music.amazon.co.jp",
        "music.amazon.fr",
        "music.amazon.it",
        "music.amazon.es",
        "music.amazon.ca",
        "music.amazon.com.au",
    ]
    .contains(&host)
    {
        Some("Amazon Music")
    } else {
        None
    }
}

/// Only a recognized single-track link may be handed to an executable.
pub(super) fn track_url(value: &str) -> Option<Url> {
    if value.len() > 1024 || value.chars().any(char::is_control) {
        return None;
    }
    let mut url = Url::parse(value).ok()?;
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    let service = service_name(&url);
    // Flacora defaults to the Spotify catalog. Such links are only inputs
    // to an explicitly configured resolver, never to a downloader.
    if service.is_none() && url.host_str() != Some("open.spotify.com") {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.filter(|p| !p.is_empty()).collect();
    let track = parts.len() >= 2
        && parts[parts.len() - 2] == "track"
        && parts.last().is_some_and(|value| {
            !value.is_empty()
                && value
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
        });
    let amazon = (service == Some("Amazon Music")
        && matches!(parts.first(), Some(&"album") | Some(&"albums")))
    .then(|| {
        url.query_pairs().find_map(|(key, id)| {
            (key == "trackAsin" && id.len() == 10 && id.bytes().all(|b| b.is_ascii_alphanumeric()))
                .then(|| id.into_owned())
        })
    })
    .flatten();
    if !track && amazon.is_none() {
        return None;
    }
    url.set_query(None);
    if let Some(id) = amazon {
        url.query_pairs_mut().append_pair("trackAsin", &id);
    }
    Some(url)
}

pub(super) struct Config {
    pub catalog: Vec<Extension>,
    pub resolvers: Vec<Extension>,
    pub downloaders: Vec<Extension>,
}
impl Config {
    pub fn read() -> Result<Self, MusicError> {
        let root = PathBuf::from(std::env::var_os("MEOWWAVE_FLACORA_HOME").ok_or_else(bad)?);
        let ids = std::env::var("MEOWWAVE_FLACORA_EXTENSIONS").map_err(|_| bad())?;
        Self::load(root, &ids)
    }
    pub fn load(root: PathBuf, ids: &str) -> Result<Self, MusicError> {
        if !root.is_absolute() {
            return Err(bad());
        }
        let root = root.canonicalize().map_err(|_| bad())?;
        let ids: Vec<_> = ids.split(',').map(str::trim).collect();
        if ids.is_empty() || ids.len() > 12 {
            return Err(bad());
        }
        let mut config = Self {
            catalog: vec![],
            resolvers: vec![],
            downloaders: vec![],
        };
        for id in ids {
            let extension = Extension::load(&root, id)?;
            if extension.is_catalog() {
                config.catalog.push(extension.clone());
            }
            if extension.is_resolver() {
                config.resolvers.push(extension.clone());
            }
            if extension.is_downloader() {
                config.downloaders.push(extension);
            }
        }
        if config.catalog.is_empty() || config.downloaders.is_empty() {
            return Err(bad());
        }
        Ok(config)
    }
}

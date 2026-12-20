//! Use the existing executable discovery, sandboxed invocation and output budget.
use std::time::Duration;

use reqwest::Url;
use serde::Deserialize;

use crate::MusicError;

pub(crate) struct Grant {
    pub url: Url,
    pub extension: &'static str,
}

#[derive(Deserialize)]
struct Selection {
    id: String,
    duration: f64,
    url: String,
    ext: String,
    format_id: String,
    has_drm: Option<bool>,
}

fn parse(bytes: &[u8], id: &str, expected: u64) -> Result<Grant, MusicError> {
    let selected: Selection =
        serde_json::from_slice(bytes).map_err(|_| MusicError::ProviderFailed)?;
    let mut url = Url::parse(&selected.url).map_err(|_| MusicError::ProviderFailed)?;
    if selected.id != id
        || selected.has_drm == Some(true)
        || selected.format_id.to_ascii_lowercase().contains("preview")
        || !(0.001..=1_200.0).contains(&selected.duration)
        || (selected.duration * 1_000.0 - expected as f64).abs() > 2_000.0
        || !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port().is_some()
        || url.fragment().is_some()
        || !url.host_str().is_some_and(|host| {
            host.strip_suffix(".music.126.net").is_some_and(|label| {
                !label.is_empty()
                    && label
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b == b'-')
            })
        })
    {
        return Err(MusicError::ProviderUnavailable);
    }
    // The public extractor may advertise HTTP for the CDN. Require TLS
    // on that same origin and path; never fall back to cleartext.
    url.set_scheme("https")
        .map_err(|_| MusicError::ProviderFailed)?;
    let extension = match selected.ext.as_str() {
        "mp3" => "mp3",
        "m4a" => "m4a",
        _ => return Err(MusicError::ProviderUnavailable),
    };
    Ok(Grant { url, extension })
}

pub(crate) fn resolve(
    id: &str,
    expected: u64,
    current: &impl Fn() -> bool,
) -> Result<Grant, MusicError> {
    if !current() {
        return Err(MusicError::ProviderFailed);
    }
    if !crate::MusicProvider::Netease.valid_id(id) {
        return Err(MusicError::InvalidQuery);
    }
    let mut command = super::command();
    command.args([
        "--no-playlist",
        "--simulate",
        "--format",
        "bestaudio[ext=mp3][format_id!*=preview]/bestaudio[ext=m4a][format_id!*=preview]",
        "--dump-single-json",
        "--",
        &format!("https://music.163.com/song?id={id}"),
    ]);
    let bytes = super::run(&mut command, Duration::from_secs(30), current)?;
    parse(&bytes, id, expected)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn requires_full_audio_same_id_valid_cdn_and_tls() {
        let mut fixture = serde_json::json!({
            "id":"123", "duration":137, "url":"http://m701.music.126.net/a.mp3",
            "ext":"mp3", "format_id":"standard"
        });
        let parse_value =
            |value: &serde_json::Value| parse(&serde_json::to_vec(value).unwrap(), "123", 136_551);
        assert_eq!(parse_value(&fixture).unwrap().url.scheme(), "https");
        for (key, invalid) in [
            ("id", serde_json::json!("124")),
            ("duration", serde_json::json!(30)),
            ("has_drm", serde_json::json!(true)),
            ("format_id", serde_json::json!("preview")),
            (
                "url",
                serde_json::json!("https://m701.music.126.net.attacker.invalid/a.mp3"),
            ),
        ] {
            let previous = fixture[key].clone();
            fixture[key] = invalid;
            assert!(parse_value(&fixture).is_err());
            fixture[key] = previous;
        }
    }
}

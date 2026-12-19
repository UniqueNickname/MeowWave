//! Experimental anonymous Yandex Music metadata, never audio or account credentials.
use std::{collections::HashSet, sync::OnceLock, time::Duration};

use serde_json::Value;
use tokio::sync::Mutex;

use super::{valid_label, Deezer, RadioHit, TrackRadio};
use crate::{
    catalog::search_key,
    metadata::{aliases::SearchAlias, backoff::RequestGate, MetadataError},
};

fn gate() -> &'static Mutex<RequestGate> {
    static GATE: OnceLock<Mutex<RequestGate>> = OnceLock::new();
    GATE.get_or_init(|| Mutex::new(RequestGate::for_provider("Yandex Music")))
}

fn id(row: &Value) -> Option<String> {
    let value = row["id"]
        .as_u64()
        .map(|n| n.to_string())
        .or_else(|| row["id"].as_str().map(str::to_owned))?;
    (!value.is_empty() && value.len() <= 20 && value.bytes().all(|b| b.is_ascii_digit()))
        .then_some(value)
}

fn hit(row: &Value) -> Option<RadioHit> {
    let mut title = row["title"].as_str()?.trim().to_owned();
    if let Some(version) = row["version"].as_str().filter(|v| !v.trim().is_empty()) {
        title.push_str(&format!(" ({})", version.trim()));
    }
    let artist = row["artists"].as_array()?.first()?["name"]
        .as_str()?
        .trim()
        .to_owned();
    let duration_ms = row["durationMs"]
        .as_u64()
        .filter(|ms| (1..=1_200_000).contains(ms));
    if row["available"].as_bool() == Some(false)
        || !valid_label(&title, 300)
        || !valid_label(&artist, 128)
        || duration_ms.is_none()
    {
        return None;
    }
    Some(RadioHit {
        artist,
        title,
        duration_ms,
    })
}

fn seed_id(data: &Value, artist: &str, title: &str, ms: Option<u64>) -> Option<String> {
    let mut ids = HashSet::new();
    for row in data["result"]["tracks"]["results"]
        .as_array()?
        .iter()
        .take(30)
    {
        let Some(candidate) = hit(row) else { continue };
        if search_key(&candidate.title) != search_key(title)
            || search_key(&candidate.artist) != search_key(artist)
            || ms.is_some_and(|expected| {
                candidate
                    .duration_ms
                    .is_none_or(|actual| expected.abs_diff(actual) > 5000)
            })
        {
            continue;
        }
        if let Some(id) = id(row) {
            ids.insert(id);
        }
    }
    if ids.len() == 1 {
        ids.into_iter().next()
    } else {
        None
    }
}

// An alternate title is evidence, not a transliteration guessed by the client.
fn alias_for_isrc(data: &Value, isrc: &str, duration: u64) -> Option<SearchAlias> {
    let mut candidates = data["result"]["tracks"]["results"]
        .as_array()?
        .iter()
        .filter_map(|row| {
            let code = row["isrc"].as_str()?;
            if !code.eq_ignore_ascii_case(isrc) {
                return None;
            }
            let candidate = hit(row)?;
            if candidate.duration_ms?.abs_diff(duration) > 5000 {
                return None;
            }
            Some(SearchAlias {
                title: candidate.title,
                artist: candidate.artist,
                album: None,
            })
        });
    let candidate = candidates.next()?;
    candidates
        .all(|other| other == candidate)
        .then_some(candidate)
}

fn similar_hits(data: &Value, seed: &str) -> Vec<RadioHit> {
    let mut seen = HashSet::new();
    data["result"]["similarTracks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|row| {
            let id = id(row)?;
            if id == seed || !seen.insert(id) {
                return None;
            }
            hit(row)
        })
        .take(30)
        .collect()
}

impl Deezer {
    pub(crate) fn yandex_enabled() -> bool {
        std::env::var("MEOWWAVE_YANDEX_METADATA_ENABLED")
            .is_ok_and(|v| matches!(v.to_ascii_lowercase().as_str(), "true" | "1" | "on"))
    }

    pub(crate) fn yandex_ready(&self) -> bool {
        Self::yandex_enabled() && gate().try_lock().is_ok_and(|g| !g.blocked())
    }

    async fn yandex_request(
        &self,
        path: &str,
        query: &[(&str, &str)],
    ) -> Result<Value, MetadataError> {
        let mut gate = gate().try_lock().map_err(|_| MetadataError::Busy)?;
        if gate.blocked() {
            return Err(MetadataError::RateLimited);
        }
        tokio::time::sleep_until(gate.next).await;
        gate.next = tokio::time::Instant::now() + Duration::from_secs(1);
        self.admit_network(
            meowwave_native_music::provider_registry::central::SourceId::YandexMusic,
        )
        .await?;
        let response = self
            .http
            .get(format!("https://api.music.yandex.net/{path}"))
            .query(query)
            .timeout(Duration::from_secs(5))
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(_) => {
                gate.failure("transport error", None);
                return Err(MetadataError::Unavailable);
            }
        };
        if !response.status().is_success() {
            let retry = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|v| v.to_str().ok())
                .and_then(|v| v.parse::<u64>().ok())
                .map(|v| v.clamp(1, 86_400));
            gate.failure(&format!("upstream HTTP {}", response.status()), retry);
            return Err(MetadataError::Unavailable);
        }
        let result = crate::metadata::read_json(response).await;
        match &result {
            Ok(_) => gate.success(),
            Err(error) => gate.failure(&error.to_string(), None),
        }
        result
    }

    pub(crate) async fn yandex_alias(
        &self,
        isrc: &str,
        duration: u64,
        artist: &str,
        title: &str,
    ) -> Result<Option<SearchAlias>, MetadataError> {
        if !Self::yandex_enabled() {
            return Ok(None);
        }
        let query = format!("{artist} {title}");
        let result = self
            .yandex_request(
                "search",
                &[("text", &query), ("type", "track"), ("page", "0")],
            )
            .await?;
        Ok(alias_for_isrc(&result, isrc, duration))
    }

    async fn yandex_radio(
        &self,
        artist: Option<&str>,
        title: &str,
        ms: Option<u64>,
    ) -> Result<TrackRadio, MetadataError> {
        let mut result = TrackRadio {
            artist: artist.map(str::to_owned),
            hits: Vec::new(),
        };
        let Some(artist) = artist else {
            return Ok(result);
        };
        let query = format!("{artist} {title}");
        let data = self
            .yandex_request(
                "search",
                &[("text", &query), ("type", "track"), ("page", "0")],
            )
            .await?;
        let Some(seed) = seed_id(&data, artist, title, ms) else {
            return Ok(result);
        };
        let data = self
            .yandex_request(&format!("tracks/{seed}/similar"), &[])
            .await?;
        result.hits = similar_hits(&data, &seed);
        Ok(result)
    }

    pub(crate) async fn combined_track_radio(
        &self,
        ytm: bool,
        source: Option<&str>,
        artist: Option<&str>,
        title: &str,
        ms: Option<u64>,
    ) -> Result<TrackRadio, MetadataError> {
        let (youtube, yandex) = tokio::join!(
            async {
                if ytm && self.ytm_ready() {
                    Some(self.ytm_radio(source, artist, title, ms).await)
                } else {
                    None
                }
            },
            async {
                if self.yandex_ready() {
                    Some(self.yandex_radio(artist, title, ms).await)
                } else {
                    None
                }
            },
        );
        let mut result = TrackRadio {
            artist: artist.map(str::to_owned),
            hits: Vec::new(),
        };
        let mut sources = Vec::new();
        let mut error = None;
        for outcome in [youtube, yandex].into_iter().flatten() {
            match outcome {
                Ok(data) => {
                    if result.artist.is_none() {
                        result.artist = data.artist;
                    }
                    sources.push(data.hits.into_iter());
                }
                Err(failure) => error = Some(failure),
            }
        }
        if sources.is_empty() {
            return Err(error.unwrap_or(MetadataError::Busy));
        }
        let mut seen = HashSet::new();
        loop {
            let mut advanced = false;
            for source in &mut sources {
                if let Some(hit) = source.next() {
                    advanced = true;
                    if seen.insert((
                        search_key(&hit.artist),
                        search_key(&hit.title),
                        hit.duration_ms,
                    )) {
                        result.hits.push(hit);
                    }
                }
            }
            if !advanced {
                break;
            }
        }
        Ok(result)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn alias_requires_provider_isrc_and_compatible_duration() {
        let row = json!({"id":123,"isrc":"RUABC2600001","title":"Песня","artists":[{"name":"Артист"}],"durationMs":180000});
        let data = json!({"result":{"tracks":{"results":[row]}}});
        assert_eq!(
            alias_for_isrc(&data, "RUABC2600001", 180000).unwrap().title,
            "Песня"
        );
        assert!(alias_for_isrc(&data, "RUABC2600002", 180000).is_none());
        assert!(alias_for_isrc(&data, "RUABC2600001", 160000).is_none());
    }

    #[test]
    fn exact_seed_and_similar_rows_are_validated() {
        let row =
            json!({"id":123,"title":"Песня","artists":[{"name":"Артист"}],"durationMs":180000});
        let data = json!({"result":{"tracks":{"results":[row.clone()]}}});
        assert_eq!(
            seed_id(&data, "Артист", "Песня", Some(180000)).as_deref(),
            Some("123")
        );
        assert!(seed_id(&data, "Другой", "Песня", Some(180000)).is_none());
        assert!(seed_id(&data, "Артист", "Песня", Some(100000)).is_none());
        let next =
            json!({"id":"124","title":"Другая","artists":[{"name":"Артист"}],"durationMs":180000});
        let data = json!({"result":{"similarTracks":[row,next.clone(),next,{"id":"invalid"}]}});
        assert_eq!(similar_hits(&data, "123").len(), 1);
    }
}

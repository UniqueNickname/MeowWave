//! Metadata-only YouTube Music radio. No audio URLs or playback credentials.
use std::collections::HashSet;

use serde_json::{json, Value};

use super::{Deezer, DiscoveryQuery, DiscoveryTrack, Scope};
use crate::{catalog::search_key, metadata::MetadataError};

mod yandex;

const CLIENT_VERSION: &str = "1.20260707.12.00";
const SONGS_PARAMS: &str = "EgWKAQIIAWoKEAkQBRAKEAMQBA==";

#[derive(Clone, Debug)]
pub(crate) struct RadioHit {
    artist: String,
    title: String,
    duration_ms: Option<u64>,
}

pub(crate) struct TrackRadio {
    pub(crate) artist: Option<String>,
    pub(crate) hits: Vec<RadioHit>,
}

fn video_id(id: &str) -> bool {
    id.len() == 11
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

fn text(value: &Value) -> String {
    value["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|run| run["text"].as_str())
        .collect::<String>()
}

fn artist_names(value: &Value) -> Vec<String> {
    value["runs"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|run| {
            run.pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
                .and_then(Value::as_str)
                == Some("MUSIC_PAGE_TYPE_ARTIST")
        })
        .filter_map(|run| run["text"].as_str())
        .filter(|name| !name.trim().is_empty() && name.chars().count() <= 128)
        .map(str::to_owned)
        .collect()
}

// Plain-text bylines are also used by WEB_REMIX. Do not treat an
// explicitly identified video channel or album as an artist.
fn byline_artists(value: &Value) -> Vec<String> {
    let names = artist_names(value);
    if !names.is_empty() {
        return names;
    }
    let linked = value["runs"].as_array().into_iter().flatten().any(|run| {
        run.pointer("/navigationEndpoint/browseEndpoint/browseEndpointContextSupportedConfigs/browseEndpointContextMusicConfig/pageType")
            .and_then(Value::as_str)
            .is_some()
    });
    if linked {
        return Vec::new();
    }
    text(value)
        .split('•')
        .next()
        .map(str::trim)
        .filter(|name| valid_label(name, 128))
        .map(str::to_owned)
        .into_iter()
        .collect()
}

fn duration(value: &str) -> Option<u64> {
    let mut parts = value.split(':');
    let minutes = parts.next()?.parse::<u64>().ok()?;
    let seconds = parts.next()?.parse::<u64>().ok()?;
    if parts.next().is_some() || seconds >= 60 || minutes > 20 {
        return None;
    }
    let ms = (minutes * 60 + seconds) * 1000;
    (1..=1_200_000).contains(&ms).then_some(ms)
}

fn renderers<'a>(value: &'a Value, key: &str) -> Vec<&'a Value> {
    let mut rows = Vec::new();
    let mut stack = vec![value];
    while let Some(value) = stack.pop() {
        if let Some(row) = value.get(key) {
            rows.push(row);
        } else if let Some(object) = value.as_object() {
            stack.extend(object.values().rev());
        } else if let Some(array) = value.as_array() {
            stack.extend(array.iter().rev());
        }
        if rows.len() >= 100 {
            break;
        }
    }
    rows
}

fn valid_label(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

fn radio_rows(value: &Value, seed: &str) -> Vec<RadioHit> {
    let mut seen = HashSet::new();
    renderers(value, "playlistPanelVideoRenderer")
        .into_iter()
        .filter_map(|row| {
            let video = row["videoId"].as_str()?;
            if !video_id(video) || video == seed || !seen.insert(video) {
                return None;
            }
            let title = text(&row["title"]);
            let artist = byline_artists(&row["longBylineText"]).into_iter().next()?;
            let duration_ms = duration(&text(&row["lengthText"]));
            (valid_label(&title, 300) && valid_label(&artist, 128)).then_some(RadioHit {
                artist,
                title,
                duration_ms,
            })
        })
        .take(30)
        .collect()
}

fn search_seed(value: &Value, artist: &str, title: &str, ms: Option<u64>) -> Option<String> {
    let mut matches = Vec::new();
    for row in renderers(value, "musicResponsiveListItemRenderer")
        .into_iter()
        .take(10)
    {
        let Some(id) = row["playlistItemData"]["videoId"]
            .as_str()
            .filter(|id| video_id(id))
        else {
            continue;
        };
        let Some(columns) = row["flexColumns"].as_array() else {
            continue;
        };
        let columns: Vec<_> = columns
            .iter()
            .map(|col| &col["musicResponsiveListItemFlexColumnRenderer"]["text"])
            .collect();
        let [name, byline, ..] = columns.as_slice() else {
            continue;
        };
        if search_key(&text(name)) != search_key(title)
            || !byline_artists(byline)
                .iter()
                .any(|name| search_key(name) == search_key(artist))
        {
            continue;
        }
        let length = text(byline)
            .split('•')
            .next_back()
            .and_then(|part| duration(part.trim()));
        let difference = match (ms, length) {
            (Some(expected), Some(actual)) if expected.abs_diff(actual) <= 5000 => {
                expected.abs_diff(actual)
            }
            (Some(_), Some(_)) => continue,
            _ => 5001,
        };
        matches.push((difference, id));
    }
    matches.sort_unstable();
    matches.first().map(|(_, id)| (*id).to_owned())
}

impl Deezer {
    async fn ytm_request(&self, path: &str, mut payload: Value) -> Result<Value, MetadataError> {
        // A single probe is shared by all songs and both background/manual radio.
        let mut gate = self.ytm_gate.try_lock().map_err(|_| MetadataError::Busy)?;
        if gate.blocked() {
            return Err(MetadataError::RateLimited);
        }
        let version =
            std::env::var("MEOWWAVE_YTM_CLIENT_VERSION").unwrap_or_else(|_| CLIENT_VERSION.into());
        payload["context"] =
            json!({"client": {"clientName":"WEB_REMIX","clientVersion":version,"hl":"en"}});
        self.admit_network(meowwave_native_music::provider_registry::central::SourceId::Youtube)
            .await?;
        let response = self
            .http
            .post(format!("{}{path}?prettyPrint=false", self.ytm_base))
            .timeout(std::time::Duration::from_secs(3))
            .header("X-YouTube-Client-Name", "67")
            .header("X-YouTube-Client-Version", &version)
            .header("Origin", "https://music.youtube.com")
            .json(&payload)
            .send()
            .await;
        let response = match response {
            Ok(response) => response,
            Err(error) => {
                gate.failure(super::super::transport_reason(&error), None);
                return Err(MetadataError::Unavailable);
            }
        };
        if !response.status().is_success() {
            let status = response.status();
            let retry = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .map(|seconds| seconds.clamp(1, 86_400));
            gate.failure(&format!("upstream HTTP {status}"), retry);
            return Err(MetadataError::Unavailable);
        }
        let result = super::super::read_json(response).await;
        match &result {
            Ok(_) => gate.success(),
            Err(error) => gate.failure(&error.to_string(), None),
        }
        result
    }

    pub(crate) fn ytm_ready(&self) -> bool {
        self.ytm_gate.try_lock().is_ok_and(|gate| !gate.blocked())
    }

    pub(crate) async fn ytm_radio(
        &self,
        source: Option<&str>,
        artist: Option<&str>,
        title: &str,
        duration_ms: Option<u64>,
    ) -> Result<TrackRadio, MetadataError> {
        if let Some(source) = source.filter(|source| video_id(source)) {
            match self.radio_for_video(source).await {
                Ok(result) if !result.hits.is_empty() => return Ok(result),
                Ok(result) if artist.is_none() => return Ok(result),
                Ok(_) => {}
                // Search cannot repair a transport failure or open circuit.
                Err(error) => return Err(error),
            }
        }
        let Some(artist) = artist else {
            return Ok(TrackRadio {
                artist: None,
                hits: Vec::new(),
            });
        };
        let query = format!("{artist} - {title}");
        let value = self
            .ytm_request(
                "/youtubei/v1/search",
                json!({"query":query,"params":SONGS_PARAMS}),
            )
            .await?;
        let Some(seed) = search_seed(&value, artist, title, duration_ms) else {
            return Ok(TrackRadio {
                artist: Some(artist.to_owned()),
                hits: Vec::new(),
            });
        };
        self.radio_for_video(&seed).await
    }

    async fn radio_for_video(&self, seed: &str) -> Result<TrackRadio, MetadataError> {
        let value = self.ytm_request(
            "/youtubei/v1/next",
            json!({"videoId":seed,"playlistId":format!("RDAMVM{seed}"),"isAudioOnly":true,"enablePersistentPlaylistPanel":true}),
        ).await?;
        let rows = renderers(&value, "playlistPanelVideoRenderer");
        let artist = rows
            .iter()
            .find(|row| row["videoId"].as_str() == Some(seed))
            .and_then(|row| byline_artists(&row["longBylineText"]).into_iter().next());
        let hits = radio_rows(&value, seed);
        if super::super::debug_enabled() {
            eprintln!(
                "YouTube Music radio: queue rows={}, usable={}",
                rows.len(),
                hits.len()
            );
        }
        Ok(TrackRadio { artist, hits })
    }

    pub(crate) async fn resolve_radio_hit(&self, hit: &RadioHit) -> Option<DiscoveryTrack> {
        let query = format!("{} {}", hit.artist, hit.title)
            .chars()
            .take(200)
            .collect();
        let result = self
            .discover(DiscoveryQuery {
                q: Some(query),
                scope: Scope::Recording,
                id: None,
                offset: 0,
            })
            .await
            .ok()?;
        let mut matches: Vec<_> = result
            .tracks
            .into_iter()
            .filter(|track| {
                search_key(&track.title) == search_key(&hit.title)
                    && (search_key(&track.artist.name) == search_key(&hit.artist)
                        || track.contributors.as_ref().is_some_and(|artists| {
                            artists
                                .iter()
                                .any(|artist| search_key(&artist.name) == search_key(&hit.artist))
                        }))
                    && hit
                        .duration_ms
                        .is_none_or(|ms| track.duration_ms.abs_diff(ms) <= 5000)
            })
            .collect();
        matches.sort_by_key(|track| {
            (
                hit.duration_ms
                    .map_or(0, |ms| track.duration_ms.abs_diff(ms)),
                track.id.clone(),
            )
        });
        matches.into_iter().next()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_music_rows_with_credited_artist_and_duration_are_used() {
        let row = json!({
            "videoId":"abcdefghijk",
            "title":{"runs":[{"text":"Song"}]},
            "longBylineText":{"runs":[{"text":"Artist","navigationEndpoint":{"browseEndpoint":{"browseEndpointContextSupportedConfigs":{"browseEndpointContextMusicConfig":{"pageType":"MUSIC_PAGE_TYPE_ARTIST"}}}}}]},
            "lengthText":{"runs":[{"text":"3:05"}]}
        });
        let value =
            json!([{"playlistPanelVideoRenderer":row.clone()}, {"playlistPanelVideoRenderer":row}]);
        let hits = radio_rows(&value, "zzzzzzzzzzz");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].duration_ms, Some(185000));
        assert!(radio_rows(&value, "abcdefghijk").is_empty());
    }
}

//! Public recording metadata for explicitly returned Flacora catalog IDs.
//! Never use this endpoint for audio, authentication, or arbitrary URL fetching.
use reqwest::{redirect::Policy, Client, Url};
use scraper::{Html, Selector};
use serde_json::{json, Value};
use std::time::Duration;

use super::{clean, isrc};
use crate::provider_registry::{diagnostics, DomainRole, ProviderId};

// Inspect the incoming catalog shape before any metadata normalization. Only
// fixed field names and JSON types are emitted; values (including IDs, URLs,
// tokens, and unexpected keys) never enter the diagnostic trace.
pub(super) fn catalog_field_shapes(item: &Value) -> Value {
    fn shape(value: Option<&Value>) -> &'static str {
        match value {
            None => "missing",
            Some(Value::Null) => "null",
            Some(Value::Bool(_)) => "boolean",
            Some(Value::Number(_)) => "number",
            Some(Value::String(_)) => "string",
            Some(Value::Array(_)) => "array",
            Some(Value::Object(_)) => "object",
        }
    }
    fn fields(value: &Value, keys: &[&str]) -> Value {
        Value::Object(
            keys.iter()
                .map(|key| ((*key).to_owned(), json!(shape(value.get(key)))))
                .collect(),
        )
    }
    const RECORDING_FIELDS: &[&str] = &[
        "duration_ms",
        "duration",
        "durationMs",
        "duration_seconds",
        "duration_s",
        "isrc",
        "ISRC",
    ];
    json!({
        "identity": fields(item, &["title", "artist", "detail", "url", "album", "artwork", "id"]),
        "recording_fields": fields(item, RECORDING_FIELDS),
        "nested_metadata": fields(&item["metadata"], RECORDING_FIELDS),
        "nested_recording": fields(&item["recording"], RECORDING_FIELDS),
        "nested_track": fields(&item["track"], RECORDING_FIELDS),
        "duration_ms_valid": super::duration(&item["duration_ms"]).is_some(),
        "isrc_valid": isrc(&item["isrc"]).is_some(),
    })
}

pub(super) const DEEZER_HOST: &str = "api.deezer.com";
pub(super) const TIDAL_HOST: &str = "tidal.com";
const LIMIT: usize = 256 * 1024;

pub(super) fn deezer_id(url: &Url) -> Option<u64> {
    if url.scheme() != "https"
        || !matches!(url.host_str(), Some("deezer.com" | "www.deezer.com"))
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let mut parts = url.path_segments()?.rev();
    let id = parts.next()?;
    if parts.next()? != "track" || id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse::<u64>().ok().filter(|id| *id > 0)
}

pub(super) fn parse_deezer(id: u64, value: &Value) -> Option<Vec<Value>> {
    if value["id"].as_u64()? != id {
        return None;
    }
    let title = clean(&value["title"], 300)?;
    let artist = clean(&value["artist"]["name"], 128)?;
    let seconds = value["duration"]
        .as_u64()
        .filter(|d| (1..=1200).contains(d))?;
    Some(vec![
        json!({"event":"recording","duration_ms":seconds * 1000,"isrc":isrc(&value["isrc"])}),
        json!({"event":"track","title":title,"artist":artist}),
    ])
}

pub(super) fn tidal_id(url: &Url) -> Option<u64> {
    if url.scheme() != "https"
        || !matches!(
            url.host_str(),
            Some("tidal.com" | "www.tidal.com" | "listen.tidal.com")
        )
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let parts: Vec<_> = url.path_segments()?.collect();
    let id = match parts.as_slice() {
        ["track", id] | ["browse", "track", id] => *id,
        _ => return None,
    };
    if id.starts_with('0') || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse::<u64>().ok().filter(|id| *id > 0)
}

fn iso_duration(value: &str) -> Option<u64> {
    let mut parts = value.strip_prefix("PT")?;
    let mut total: u64 = 0;
    let mut previous = 4;
    while !parts.is_empty() {
        let end = parts.find(|c: char| !c.is_ascii_digit())?;
        let count: u64 = parts[..end].parse().ok()?;
        let (order, factor) = match parts.as_bytes()[end] {
            b'H' => (3, 3600),
            b'M' => (2, 60),
            b'S' => (1, 1),
            _ => return None,
        };
        if order >= previous {
            return None;
        }
        previous = order;
        total = total.checked_add(count.checked_mul(factor)?)?;
        parts = &parts[end + 1..];
    }
    (1..=1200).contains(&total).then_some(total * 1000)
}

pub(super) fn parse_tidal(id: u64, html: &str) -> Option<Vec<Value>> {
    let document = Html::parse_document(html);
    let selector = Selector::parse(r#"script[type="application/ld+json"]"#).ok()?;
    let expected = format!("https://{TIDAL_HOST}/track/{id}");
    for script in document.select(&selector).take(32) {
        let Ok(value) = serde_json::from_str::<Value>(&script.text().collect::<String>()) else {
            continue;
        };
        if value["@type"] != "MusicRecording"
            || value["@id"] != expected
            || value["url"] != expected
        {
            continue;
        }
        let title = clean(&value["name"], 300)?;
        let artists = value["byArtist"]
            .as_array()?
            .iter()
            .map(|artist| clean(&artist["name"], 128))
            .collect::<Option<Vec<_>>>()?;
        let artist = clean(&Value::String(artists.join(", ")), 128)?;
        let duration_ms = iso_duration(value["duration"].as_str()?)?;
        return Some(vec![
            json!({"event":"recording","duration_ms":duration_ms,"isrc":isrc(&value["isrcCode"])}),
            json!({"event":"track","title":title,"artist":artist}),
        ]);
    }
    None
}

pub(super) fn fetch(url: &Url, remaining: Duration) -> Option<Vec<Value>> {
    let (host, id) = if let Some(id) = deezer_id(url) {
        (DEEZER_HOST, id)
    } else if let Some(id) = tidal_id(url) {
        (TIDAL_HOST, id)
    } else {
        crate::search_trace::event("flacora_metadata_lookup", || {
            json!({
                "service": super::manifest::service_name(url), "result": "direct_lookup_unsupported",
            })
        });
        return None;
    };
    let timeout = remaining.min(Duration::from_secs(4));
    if timeout.is_zero() {
        crate::search_trace::event("flacora_metadata_lookup", || {
            json!({
                "service": super::manifest::service_name(url), "result": "time_budget_exhausted",
            })
        });
        return None;
    }
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .ok()?
        .block_on(async {
            let client = Client::builder()
                .https_only(true)
                .redirect(Policy::none())
                .timeout(timeout)
                .connect_timeout(timeout.min(Duration::from_secs(2)))
                .user_agent(concat!("MeowWave/", env!("CARGO_PKG_VERSION")))
                .build()
                .ok()?;
            let response = client
                .get(format!("https://{host}/track/{id}"))
                .send()
                .await
                .map_err(|error| {
                    crate::search_trace::event("flacora_metadata_lookup", || json!({
                        "service": super::manifest::service_name(url),
                        "result": if error.is_timeout() { "timeout" } else if error.is_connect() { "connect_failed" } else { "transport_failed" },
                    }));
                })
                .ok()?;
            crate::search_trace::event("flacora_metadata_http_response", || json!({
                "service": super::manifest::service_name(url), "status": response.status().as_u16(),
            }));
            let mut response = response.error_for_status().ok()?;
            if response.url().host_str() != Some(host) {
                return None;
            }
            diagnostics::record(ProviderId::Flacora, DomainRole::Descriptor, host);
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.ok()? {
                if bytes.len().saturating_add(chunk.len()) > LIMIT {
                    return None;
                }
                bytes.extend_from_slice(&chunk);
            }
            if host == DEEZER_HOST {
                parse_deezer(id, &serde_json::from_slice(&bytes).ok()?)
            } else {
                parse_tidal(id, std::str::from_utf8(&bytes).ok()?)
            }
        })
}

// A catalog's independently confirmed recording remains authoritative.
// A resolver may supply exact links without duration, but conflicting recording
// evidence cannot expand the set of available download targets.
pub(super) fn merge_resolver_evidence(evidence: &mut Vec<Value>, result: Vec<Value>) {
    if evidence.is_empty() {
        *evidence = result;
        return;
    }
    let verified = evidence.iter().find(|e| e["event"] == "recording");
    let consistent = result
        .iter()
        .filter(|e| e["event"] == "recording")
        .all(|e| {
            e["ambiguous"] != true
                && super::duration(&e["duration_ms"]).is_none_or(|actual| {
                    verified
                        .and_then(|v| super::duration(&v["duration_ms"]))
                        .is_some_and(|expected| crate::matching::duration_matches(expected, actual))
                })
                && super::isrc(&e["isrc"]).is_none_or(|actual| {
                    verified
                        .and_then(|v| super::isrc(&v["isrc"]))
                        .is_none_or(|expected| expected == actual)
                })
        });
    if consistent {
        evidence.extend(result.into_iter().filter(|e| e["event"] == "links"));
    }
}

// Do not borrow duration for a different version of a recording. ISRC evidence
// must agree across catalog and resolver observations whenever both supply it.
pub(super) fn conflicting_isrc(item: &Value, evidence: &[Value]) -> bool {
    let ids: std::collections::BTreeSet<_> = std::iter::once(item)
        .chain(evidence.iter().filter(|e| e["event"] == "recording"))
        .filter_map(|e| isrc(&e["isrc"]))
        .collect();
    ids.len() > 1
}

/// Restore missing Qobuz duration only from independently identified catalog
/// metadata. No source authorization, media acquisition or matching policy is
/// changed; the verified file still has to pass the ordinary validation.
pub(super) fn corroborated_qobuz_duration(
    pending: &super::Candidate,
    confirmed: &[super::Candidate],
) -> Result<u64, &'static str> {
    use crate::matching::{equivalent, versions_compatible};
    let Some(expected_isrc) = pending.isrc.as_ref() else {
        return Err("missing_duration_unverified_isrc");
    };
    if pending.track.duration_ms.is_some()
        || pending.urls.first().and_then(super::manifest::service_name) != Some("Qobuz")
    {
        return Err("not_missing_qobuz_duration");
    }
    let mut durations = Vec::new();
    for other in confirmed {
        if other.isrc.as_ref() != Some(expected_isrc)
            || !matches!(
                other.urls.first().and_then(super::manifest::service_name),
                Some("Deezer" | "Tidal")
            )
        {
            continue;
        }
        let Some(ms) = other
            .track
            .duration_ms
            .filter(|ms| (1000..=1_200_000).contains(ms))
        else {
            continue;
        };
        if !equivalent(&pending.track.title, &other.track.title)
            || !versions_compatible(&pending.track.title, &other.track.title)
            || pending.track.artists.len() != other.track.artists.len()
            || !pending
                .track
                .artists
                .iter()
                .zip(&other.track.artists)
                .all(|(a, b)| equivalent(a, b))
        {
            return Err("missing_duration_identity_conflict");
        }
        durations.push(ms);
    }
    let min = durations
        .iter()
        .min()
        .ok_or("missing_duration_unconfirmed")?;
    let max = durations.iter().max().expect("nonempty duration evidence");
    if max - min > 1000 {
        return Err("missing_duration_conflicting_evidence");
    }
    Ok(*min)
}

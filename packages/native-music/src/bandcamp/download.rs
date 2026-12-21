//! Only the public free download flow issues a file. Stream URLs never enter it.
use super::{bounded, parse, request, Client, MusicError, Url, PAGE_LIMIT};
use serde_json::Value;
use std::time::{SystemTime, UNIX_EPOCH};

fn https(url: &Url) -> bool {
    url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && url.fragment().is_none()
        && url.as_str().len() <= 4096
}

fn param(url: &Url, key: &str, expected: &str) -> bool {
    let mut values = url.query_pairs().filter(|(k, _)| k == key);
    values.next().is_some_and(|(_, v)| v == expected) && values.next().is_none()
}

fn page(url: &Url) -> bool {
    https(url)
        && url.host_str() == Some("bandcamp.com")
        && url.path() == "/download"
        && param(url, "type", "track")
}

pub(super) fn free_page(root: &Value, row: &Value, id: u64) -> Option<Url> {
    let current = &root["current"];
    if !parse::enabled(&row["is_downloadable"])
        || ["require_email", "require_email_0", "is_set_price_only"]
            .iter()
            .any(|name| parse::enabled(&current[*name]))
        || current["minimum_price"]
            .as_f64()
            .is_some_and(|amount| amount != 0.0)
    {
        return None;
    }
    let url = Url::parse(root["freeDownloadPage"].as_str()?).ok()?;
    (page(&url) && param(&url, "id", &id.to_string())).then_some(url)
}

fn numbered_host(url: &Url, prefix: &str, suffix: &str) -> bool {
    url.host_str()
        .and_then(|s| s.strip_prefix(prefix))
        .and_then(|s| s.strip_suffix(suffix))
        .is_some_and(|n| (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

fn ticket(url: &Url, path: &str) -> bool {
    https(url)
        && numbered_host(url, "popplers", ".bandcamp.com")
        && url.path() == path
        && param(url, "enc", "mp3-320")
}

pub(super) fn endpoint(url: &Url) -> bool {
    page(url) || ticket(url, "/statdownload/track")
}

pub(super) fn media(url: &Url) -> bool {
    https(url)
        && numbered_host(url, "p", ".bcbits.com")
        && url.path().starts_with("/download/track/")
}

fn file_ticket(html: &str, id: u64, key: &str) -> Option<Url> {
    let data = parse::attribute(html, "data-blob=")?;
    let blob: Value = serde_json::from_str(&parse::entities(data)).ok()?;
    let items = blob["download_items"].as_array()?;
    let [item] = items.as_slice() else {
        return None;
    };
    let source = Url::parse(item["page_url"].as_str()?).ok()?;
    if item["item_id"].as_u64() != Some(id)
        || item["type"] != "track"
        || parse::canonical_key(&source).as_deref() != Some(key)
        || item["payment_type"] != "free"
        || !parse::enabled(&item["band_enabled"])
        || ["is_preorder", "killed", "stale_free_download"]
            .iter()
            .any(|name| parse::enabled(&item[*name]))
    {
        return None;
    }
    let url = Url::parse(item.pointer("/downloads/mp3-320/url")?.as_str()?).ok()?;
    (ticket(&url, "/download/track") && param(&url, "id", &id.to_string())).then_some(url)
}

enum Status {
    Ready(Url),
    Refresh(Url),
}

fn status(body: &str, id: u64) -> Option<Status> {
    // Some responses wrap JSON in the site's callback. Never execute JavaScript.
    let body = body.trim();
    let json =
        if let Some(call) = body.strip_prefix("if ( window.Downloads ) { Downloads.statResult") {
            call.trim().strip_prefix('(')?.strip_suffix(") };")?.trim()
        } else {
            body
        };
    let result: Value = serde_json::from_str(json).ok()?;
    let id = id.to_string();
    match result["result"].as_str()? {
        "ok" => {
            let url = Url::parse(result["download_url"].as_str()?).ok()?;
            (media(&url)
                && param(&url, "id", &id)
                && url.path().ends_with(&format!("/mp3-320/{id}")))
            .then_some(Status::Ready(url))
        }
        "err" if result["errortype"] == "ExpiredFreeDownloadError" => {
            let url = Url::parse(result["retry_url"].as_str()?).ok()?;
            (ticket(&url, "/download/track") && param(&url, "id", &id))
                .then_some(Status::Refresh(url))
        }
        _ => None,
    }
}

pub(super) async fn resolve(
    client: &Client,
    page: Option<Url>,
    id: u64,
    key: &str,
    current: &impl Fn() -> bool,
) -> Result<Url, MusicError> {
    let unavailable = MusicError::ProviderUnavailable;
    let page = page.ok_or_else(|| {
        crate::search_trace::event(
            "bandcamp_download_skipped",
            || serde_json::json!({"reason":"no_free_track_download"}),
        );
        unavailable
    })?;
    let response = request(client, page, None, false, current).await?;
    let html = bounded(response, PAGE_LIMIT, current).await?;
    let mut url = file_ticket(
        std::str::from_utf8(&html).map_err(|_| unavailable)?,
        id,
        key,
    )
    .ok_or(unavailable)?;
    for attempt in 0..2 {
        url.set_path("/statdownload/track");
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| unavailable)?
            .as_millis();
        url.query_pairs_mut()
            .append_pair(".rand", &stamp.to_string())
            .append_pair(".vrs", "1");
        let response = request(client, url, None, false, current).await?;
        let bytes = bounded(response, 32 * 1024, current).await?;
        match status(std::str::from_utf8(&bytes).map_err(|_| unavailable)?, id) {
            Some(Status::Ready(file)) => return Ok(file),
            Some(Status::Refresh(next)) if attempt == 0 => url = next,
            _ => return Err(unavailable),
        }
    }
    Err(unavailable)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn free_offer_requires_matching_item_and_canonical_page() {
        let root = json!({"freeDownloadPage":"https://bandcamp.com/download?type=track&id=42","current":{"minimum_price":0}});
        let row = json!({"is_downloadable":true});
        assert!(free_page(&root, &row, 42).is_some());
        assert!(free_page(&root, &row, 43).is_none());
        for (field, value) in [
            ("require_email", json!(true)),
            ("require_email_0", json!(1)),
            ("minimum_price", json!(1.5)),
        ] {
            let mut blocked = root.clone();
            blocked["current"][field] = value;
            assert!(free_page(&blocked, &row, 42).is_none());
        }
        let item = json!({"type":"track","item_id":42,"page_url":"https://artist.bandcamp.com/track/song","band_enabled":1,
          "payment_type":"free","downloads":{"mp3-320":{"url":"https://popplers5.bandcamp.com/download/track?id=42&enc=mp3-320"}}});
        let page = |item: Value| format!("<div data-blob='{}'>", json!({"download_items":[item]}));
        assert!(file_ticket(&page(item.clone()), 42, "artist/song").is_some());
        assert!(file_ticket(&page(item.clone()), 42, "other/song").is_none());
        let mut paid = item;
        paid["payment_type"] = json!("paid");
        assert!(file_ticket(&page(paid), 42, "artist/song").is_none());
    }

    #[test]
    fn only_typed_expiry_allows_a_same_track_refresh() {
        let expired = r#"if ( window.Downloads ) { Downloads.statResult ( {"result":"err","errortype":"ExpiredFreeDownloadError","retry_url":"https://popplers5.bandcamp.com/download/track?id=42&enc=mp3-320"} ) };"#;
        assert!(matches!(status(expired, 42), Some(Status::Refresh(_))));
        assert!(status(expired, 43).is_none());
        assert!(status(
            &expired.replace("ExpiredFreeDownloadError", "QuotaExceeded"),
            42
        )
        .is_none());
        let ready = r#"{"result":"ok","download_url":"https://p4.bcbits.com/download/track/example/mp3-320/42?id=42"}"#;
        assert!(matches!(status(ready, 42), Some(Status::Ready(_))));
        for malformed in [
            ready.replace("p4.bcbits.com", "evil.test"),
            ready.replace("https", "http"),
            ready.replace("?id=42", "?id=42&id=43"),
            ready.replace("/42?", "/43?"),
        ] {
            assert!(status(&malformed, 42).is_none());
        }
    }
}

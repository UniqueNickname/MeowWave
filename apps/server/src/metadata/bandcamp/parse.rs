//! Project only public descriptive fields. Audio availability does not determine metadata.
use super::{DiscoveryResult, MetadataError, Scope};
use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryArtist, DiscoveryTrack};
use meowwave_native_music::{
    bandcamp::{attribute, entities},
    bandcamp_artwork::cover_url,
    discovery_id::Entity,
};
use reqwest::Url;
use serde_json::Value;
use std::collections::{BTreeMap, HashSet};

#[derive(Default)]
pub(super) struct Page {
    pub result: DiscoveryResult,
    pub locators: BTreeMap<String, String>,
    pub tracks: Vec<(String, Url)>,
    pub cover: Option<Url>,
}

fn segment(value: &str, limit: usize) -> bool {
    (1..=limit).contains(&value.len())
        && !value.starts_with('-')
        && !value.ends_with('-')
        && value
            .bytes()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
}

pub(super) fn kind(url: &Url) -> Option<Entity> {
    let host = url.host_str()?.strip_suffix(".bandcamp.com")?;
    if !segment(host, 63)
        || matches!(host, "www" | "api" | "daily" | "help" | "get" | "login")
        || url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return None;
    }
    match url.path() {
        "/music" => Some(Entity::Artist),
        path if path
            .strip_prefix("/track/")
            .is_some_and(|v| segment(v, 128)) =>
        {
            Some(Entity::Track)
        }
        path if path
            .strip_prefix("/album/")
            .is_some_and(|v| segment(v, 128)) =>
        {
            Some(Entity::Album)
        }
        _ => None,
    }
}

pub(super) fn text(v: &Value, limit: usize) -> Option<String> {
    let value = v.as_str()?.trim();
    (!value.is_empty() && value.chars().count() <= limit && !value.chars().any(char::is_control))
        .then(|| value.to_owned())
}

pub(super) fn number(v: &Value) -> Option<u64> {
    v.as_u64().filter(|id| *id > 0)
}
pub(super) fn flag(v: &Value) -> bool {
    v == true || v == 1
}
pub(super) fn data(html: &str, key: &str) -> Option<Value> {
    serde_json::from_str(&entities(attribute(html, key)?)).ok()
}

fn cover(value: &Value) -> Option<String> {
    cover_url(value.as_str()?).map(Into::into)
}

fn numbered_cover(value: &Value, prefix: &str) -> Option<String> {
    let id = number(value)?;
    cover(&serde_json::Value::String(format!(
        "https://f4.bcbits.com/img/{prefix}{id:010}_9.jpg"
    )))
}

fn artist_cover(html: &str, band: &Value) -> Option<String> {
    numbered_cover(&band["image_id"], "").or_else(|| {
        html.split("<meta")
            .skip(1)
            .filter_map(|tag| tag.split_once('>'))
            .find_map(|(tag, _)| {
                if attribute(tag, "property=")? != "og:image" {
                    return None;
                }
                cover_url(&entities(attribute(tag, "content=")?)).map(Into::into)
            })
    })
}

fn artist(id: u64, name: String) -> DiscoveryArtist {
    DiscoveryArtist {
        id: Entity::Artist.bandcamp(id),
        name,
        artwork: None,
        release_count: None,
    }
}
fn album(id: u64, title: String, by: &DiscoveryArtist) -> DiscoveryAlbum {
    DiscoveryAlbum {
        import_track_count: None,
        id: Entity::Album.bandcamp(id),
        title,
        artist: Some(by.clone()),
        artwork: None,
        release_date: None,
        release_type: Some("album".into()),
    }
}

impl Page {
    fn remember(&mut self, id: &str, url: &Url) -> Option<()> {
        kind(url)?.bandcamp_number(id)?;
        self.locators.insert(id.into(), url.to_string());
        Some(())
    }

    fn add_artist(&mut self, id: u64, name: String, url: &Url) -> Option<DiscoveryArtist> {
        let value = artist(id, name);
        self.remember(&value.id, &url.join("/music").ok()?)?;
        Some(value)
    }

    fn hint(&mut self, row: &Value, scope: Scope) -> Option<()> {
        let ty = row["type"].as_str()?;
        let id = number(&row["id"])?;
        let name = text(&row["name"], 300)?;
        if ty == "b" && matches!(scope, Scope::All | Scope::Artist) {
            let url = Url::parse(row["item_url_root"].as_str()?).ok()?;
            let mut band = self.add_artist(id, text(&row["name"], 128)?, &url)?;
            band.artwork = cover(&row["img"]);
            self.result.artists.push(band);
        } else if ty == "a" && matches!(scope, Scope::All | Scope::Release) {
            let url = Url::parse(row["item_url_path"].as_str()?).ok()?;
            let band = self.add_artist(
                number(&row["band_id"])?,
                text(&row["band_name"], 128)?,
                &url,
            )?;
            let mut value = album(id, name, &band);
            // Autocomplete sometimes omits the album-art prefix from img.
            value.artwork = numbered_cover(&row["art_id"], "a").or_else(|| cover(&row["img"]));
            self.remember(&value.id, &url)?;
            self.result.albums.push(value);
        } else if ty == "t" && matches!(scope, Scope::All | Scope::Recording) {
            let url = Url::parse(row["item_url_path"].as_str()?).ok()?;
            if kind(&url) == Some(Entity::Track) {
                self.tracks.push((Entity::Track.bandcamp(id), url));
            }
        }
        Some(())
    }
}

pub(super) fn hints(payload: &[u8], scope: Scope, query: &str) -> Result<Page, MetadataError> {
    let data: Value =
        serde_json::from_slice(payload).map_err(|_| MetadataError::InvalidResponse)?;
    let rows = data
        .pointer("/auto/results")
        .and_then(Value::as_array)
        .ok_or(MetadataError::InvalidResponse)?;
    let mut rows: Vec<_> = rows.iter().take(30).collect();
    let key = crate::catalog::search_key(query);
    rows.sort_by_key(|row| {
        let name = crate::catalog::search_key(row["name"].as_str().unwrap_or(""));
        let by = crate::catalog::search_key(row["band_name"].as_str().unwrap_or(""));
        !(name == key || format!("{by} {name}") == key)
    });
    let mut page = Page::default();
    let mut seen = HashSet::new();
    for row in rows {
        if seen.insert((row["type"].as_str(), row["id"].as_u64())) {
            page.hint(row, scope);
        }
    }
    Ok(page)
}

fn parent(
    html: &str,
    root: &Value,
    by: &DiscoveryArtist,
    page: &mut Page,
) -> Option<DiscoveryAlbum> {
    let raw = html
        .split_once(r#"<script type="application/ld+json">"#)?
        .1
        .split_once("</script>")?
        .0;
    let ld: Value = serde_json::from_str(raw).ok()?;
    let info = &ld["inAlbum"];
    let url = Url::parse(info.pointer("/albumRelease/0/@id")?.as_str()?).ok()?;
    let mut value = album(
        number(&root["current"]["album_id"])?,
        text(&info["name"], 300)?,
        by,
    );
    if !page
        .locators
        .get(&value.artist.as_ref()?.id)
        .is_some_and(|artist| {
            Url::parse(artist)
                .ok()
                .is_some_and(|artist| artist.host_str() == url.host_str())
        })
    {
        return None;
    }
    value.artwork = page.cover.as_ref().map(ToString::to_string);
    page.remember(&value.id, &url)?;
    Some(value)
}

fn track(
    row: &Value,
    by: &DiscoveryArtist,
    release: &Option<DiscoveryAlbum>,
) -> Option<DiscoveryTrack> {
    if ["private", "is_draft", "unreleased_track"]
        .iter()
        .any(|field| flag(&row[*field]))
    {
        return None;
    }
    let duration = row["duration"]
        .as_f64()
        .filter(|s| (1.0..=1200.0).contains(s))?;
    // A label/compilation owner is not an identity for a differently credited artist.
    if let Some(name) = text(&row["artist"], 128) {
        if name != by.name {
            return None;
        }
    }
    Some(DiscoveryTrack {
        id: Entity::Track.bandcamp(number(&row["track_id"])?),
        title: text(&row["title"], 300)?,
        artist: by.clone(),
        contributors: Some(Vec::new()),
        album: release.clone(),
        duration_ms: (duration * 1000.).round() as u64,
        explicit: None,
        search_aliases: None,
    })
}

fn release_page(html: &str, url: &Url, entity: Entity) -> Option<Page> {
    let root = data(html, "data-tralbum=")?;
    let current = &root["current"];
    let id = number(&root["id"])?;
    if number(&current["id"])? != id
        || Url::parse(root["url"].as_str()?).ok()? != *url
        || flag(&current["private"])
        || flag(&current["killed"])
        || flag(&root["is_private_stream"])
    {
        return None;
    }
    let mut page = Page {
        cover: numbered_cover(&root["art_id"], "a").and_then(|raw| cover_url(&raw)),
        ..Page::default()
    };
    let mut by = page.add_artist(
        number(&current["band_id"])?,
        text(&root["artist"], 128)?,
        url,
    )?;
    if let Some(band) = data(html, "data-band=") {
        if number(&band["id"])? != number(&current["band_id"])?
            || text(&band["name"], 128)? != by.name
        {
            return None;
        }
        by.artwork = numbered_cover(&band["image_id"], "");
    }
    let release = match entity {
        Entity::Album if root["item_type"] == "album" => {
            let mut value = album(id, text(&current["title"], 300)?, &by);
            value.artwork = page.cover.as_ref().map(ToString::to_string);
            value.release_date = current["release_date"].as_str().and_then(date);
            page.remember(&value.id, url)?;
            page.result.albums.push(value.clone());
            Some(value)
        }
        Entity::Track if root["item_type"] == "track" => parent(html, &root, &by, &mut page),
        _ => return None,
    };
    let rows = root["trackinfo"].as_array()?;
    for row in rows.iter().take(200) {
        let Some(value) = track(row, &by, &release) else {
            page.result.partial = true;
            continue;
        };
        let location = if entity == Entity::Track {
            if value.id != Entity::Track.bandcamp(id) {
                continue;
            }
            url.clone()
        } else {
            let Some(link) = row["title_link"].as_str().and_then(|v| url.join(v).ok()) else {
                page.result.partial = true;
                continue;
            };
            if link.host_str() != url.host_str() {
                page.result.partial = true;
                continue;
            }
            link
        };
        if page.remember(&value.id, &location).is_some() {
            page.result.tracks.push(value);
        } else {
            page.result.partial = true
        }
    }
    page.result.partial |= rows.len() > 200;
    if entity == Entity::Track && page.result.tracks.len() != 1 {
        return None;
    }
    Some(page)
}

pub(super) fn date(value: &str) -> Option<String> {
    let mut words = value.split_whitespace();
    let day = words.next()?.parse().ok()?;
    let month = words.next()?;
    let year = words.next()?.parse().ok()?;
    let month = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ]
    .iter()
    .position(|s| *s == month)?
        + 1;
    Some(
        time::Date::from_calendar_date(year, time::Month::try_from(month as u8).ok()?, day)
            .ok()?
            .to_string(),
    )
}

fn artist_page(html: &str, url: &Url) -> Option<Page> {
    let band = data(html, "data-band=")?;
    let id = number(&band["id"])?;
    let mut page = Page::default();
    let mut by = page.add_artist(id, text(&band["name"], 128)?, url)?;
    by.artwork = artist_cover(html, &band);
    page.cover = by.artwork.as_deref().and_then(cover_url);
    let mut rows = Vec::new();
    for part in html.split("<li data-item-id=").skip(1).take(200) {
        let Some((item, _)) = part.split_once("</li>") else {
            continue;
        };
        let Some(raw) = item
            .strip_prefix('"')
            .and_then(|v| v.split_once('"'))
            .and_then(|(k, _)| k.strip_prefix("album-"))
        else {
            continue;
        };
        let Some(title) = item
            .split_once(r#"<p class="title">"#)
            .and_then(|(_, v)| v.split_once('<'))
            .map(|(t, _)| entities(t.trim()))
        else {
            continue;
        };
        rows.push(serde_json::json!({
            "id": raw.parse::<u64>().ok(),
            "type": "album",
            "title": title,
            "page_url": attribute(item, "href="),
            "artwork": item.split_once("<img").and_then(|(_, image)| attribute(image, "src=")),
            "band_id": attribute(item, "data-band-id=").and_then(|v| v.parse::<u64>().ok()),
        }));
    }
    if let Some(Value::Array(extra)) = data(html, "data-client-items=") {
        rows.extend(extra)
    }
    let mut seen = HashSet::new();
    for row in rows.iter().take(200) {
        if row["type"] != "album" || number(&row["band_id"]) != Some(id) {
            continue;
        }
        let (Some(number), Some(title), Some(link)) = (
            number(&row["id"]),
            text(&row["title"], 300),
            row["page_url"].as_str().and_then(|s| url.join(s).ok()),
        ) else {
            continue;
        };
        let mut value = album(number, title, &by);
        value.artwork = cover(&row["artwork"]).or_else(|| numbered_cover(&row["art_id"], "a"));
        if link.host_str() == url.host_str()
            && page.remember(&value.id, &link).is_some()
            && seen.insert(number)
        {
            page.result.albums.push(value)
        }
    }
    page.result.partial = rows.len() > 200;
    page.result.artists.push(by);
    Some(page)
}

pub(super) fn detail(
    html: &[u8],
    url: &Url,
    expected: Option<&str>,
) -> Result<Page, MetadataError> {
    let invalid = MetadataError::InvalidResponse;
    let html = std::str::from_utf8(html).map_err(|_| MetadataError::InvalidResponse)?;
    let page = match kind(url) {
        Some(Entity::Artist) => artist_page(html, url),
        Some(entity) => release_page(html, url, entity),
        None => None,
    }
    .ok_or(invalid)?;
    if expected.is_some_and(|key| page.locators.get(key).map(String::as_str) != Some(url.as_str()))
    {
        return Err(MetadataError::InvalidResponse);
    }
    Ok(page)
}

//! Parse the public search table, release track list and explicit per-track offers.
use reqwest::Url;
use scraper::{ElementRef, Html, Selector};
use std::collections::HashSet;

use super::{artwork_url, media_url, url_policy::album_slug, SongPage};

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AlbumHit {
    pub slug: String,
    pub title: String,
    pub artwork: Option<Url>,
    pub year: Option<u16>,
    pub version: Option<String>,
    pub platform: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Track {
    pub page: SongPage,
    pub title: String,
    pub disc: Option<u16>,
    pub position: Option<u16>,
    pub duration_ms: Option<u32>,
    pub artist: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Album {
    pub summary: AlbumHit,
    pub tracks: Vec<Track>,
    pub partial: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ParseError {
    InvalidPage,
    UnexpectedMarkup,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Format {
    Mp3,
    Flac,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Offer {
    pub url: Url,
    pub format: Format,
}

fn selector(pattern: &str) -> Selector {
    Selector::parse(pattern).expect("static KHInsider selector")
}

fn text(node: ElementRef<'_>, max: usize) -> Option<String> {
    let value = node.text().collect::<Vec<_>>().join("");
    clean(&value, max)
}

fn clean(raw: &str, max: usize) -> Option<String> {
    let value = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    (!value.is_empty() && value.chars().count() <= max).then_some(value)
}

fn image(node: &ElementRef<'_>, page: &Url, pattern: &str) -> Option<Url> {
    node.select(&selector(pattern)).find_map(|node| {
        let raw = node.attr("src").or_else(|| node.attr("content"))?;
        let url = page.join(raw).ok()?;
        artwork_url(&url).then_some(url)
    })
}

fn year(raw: &str) -> Option<u16> {
    let value = raw.trim().parse().ok()?;
    (1970..=2100).contains(&value).then_some(value)
}

fn value(columns: &[ElementRef<'_>], index: usize, max: usize) -> Option<String> {
    columns.get(index).and_then(|column| text(*column, max))
}

pub fn parse_search(html: &str, page: &Url) -> Result<Vec<AlbumHit>, ParseError> {
    if !super::url_policy::page_allowed(page) || page.path() != "/search" {
        return Err(ParseError::InvalidPage);
    }
    let doc = Html::parse_document(html);
    let table = selector("table.albumList");
    let Some(table) = doc.select(&table).next() else {
        let heading = selector("#pageContent p, #pageContent h2");
        if doc
            .select(&heading)
            .filter_map(|node| text(node, 200))
            .any(|value| {
                let value = value.to_ascii_lowercase();
                value.starts_with("no results") || value.starts_with("no albums found")
            })
        {
            return Ok(Vec::new());
        }
        return Err(ParseError::UnexpectedMarkup);
    };
    let row = selector("tr");
    let td = selector("td");
    let links = selector("a[href]");
    let mut seen = HashSet::new();
    Ok(table
        .select(&row)
        .take(80)
        .filter_map(|row| {
            let columns: Vec<_> = row.select(&td).collect();
            let (title, slug) = row.select(&links).find_map(|anchor| {
                let url = page.join(anchor.attr("href")?).ok()?;
                Some((text(anchor, 300)?, album_slug(&url)?.to_owned()))
            })?;
            seen.insert(slug.clone()).then(|| AlbumHit {
                slug,
                title,
                artwork: image(&row, page, "img[src]"),
                platform: value(&columns, 2, 130),
                version: value(&columns, 3, 80),
                year: value(&columns, 4, 8).as_deref().and_then(year),
            })
        })
        .take(20)
        .collect())
}

fn tag(raw: &str, label: &str) -> Option<String> {
    let rest = raw.split_once(label)?.1;
    let labels = [
        "Platforms:",
        "Year:",
        "Album type:",
        "Published by:",
        "Developed by:",
        "Number of Files:",
        "Total Filesize:",
        "Date Added:",
        "Uploaded by:",
    ];
    let end = labels
        .iter()
        .filter_map(|next| rest.find(next))
        .min()
        .unwrap_or(rest.len());
    clean(&rest[..end], 130)
}

fn duration(raw: &str) -> Option<u32> {
    let (minutes, seconds) = raw.split_once(':')?;
    if minutes.len() > 3 || seconds.len() != 2 {
        return None;
    }
    let m: u32 = minutes.parse().ok()?;
    let s: u32 = seconds.parse().ok()?;
    (s < 60 && m * 60 + s > 0).then_some((m * 60 + s) * 1000)
}

pub fn parse_album(html: &str, page: &Url) -> Result<Album, ParseError> {
    let slug = album_slug(page).ok_or(ParseError::InvalidPage)?;
    let doc = Html::parse_document(html);
    let title = doc
        .select(&selector("#pageContent h2, main h2"))
        .find_map(|node| text(node, 300))
        .ok_or(ParseError::UnexpectedMarkup)?;
    let table = doc
        .select(&selector("#songlist"))
        .next()
        .ok_or(ParseError::UnexpectedMarkup)?;
    let tags = doc
        .select(&selector("#pageContent > p"))
        .filter_map(|node| text(node, 2000))
        .find(|p| p.contains("Year:") || p.contains("Platforms:") || p.contains("Album type:"))
        .unwrap_or_default();
    let summary = AlbumHit {
        slug: slug.to_owned(),
        title,
        artwork: doc.select(&selector("html")).next().and_then(|root| {
            image(
                &root,
                page,
                "[class*='albumImage'] img[src], meta[property='og:image']",
            )
        }),
        platform: tag(&tags, "Platforms:"),
        version: tag(&tags, "Album type:"),
        year: tag(&tags, "Year:").as_deref().and_then(year),
    };
    let header: Vec<_> = table
        .select(&selector("#songlist_header th, thead th"))
        .map(|node| text(node, 50).unwrap_or_default().to_ascii_lowercase())
        .collect();
    let index = |aliases: &[&str]| {
        header
            .iter()
            .position(|heading| aliases.contains(&heading.as_str()))
    };
    let disc = index(&["disc", "cd"]);
    let position = index(&["#", "track", "track #"]);
    let credit = index(&["artist", "composer"]);
    let title = selector("td.songName a[href], a[href]");
    let td = selector("td");
    let mut seen = HashSet::new();
    let mut tracks = Vec::new();
    let mut partial = false;
    for row in table.select(&selector("tr")).take(501) {
        let Some((page, title)) = row.select(&title).find_map(|node| {
            let target = SongPage::parse(&page.join(node.attr("href")?).ok()?)?;
            let title = text(node, 300)?;
            (target.album() == slug && !matches!(title.as_str(), "get_app" | "playlist_add"))
                .then_some((target, title))
        }) else {
            continue;
        };
        if !seen.insert(page.clone()) {
            continue;
        }
        let cells: Vec<_> = row.select(&td).collect();
        let at = |column: Option<usize>| value(&cells, column?, 128);
        let number = |col| at(col)?.parse::<u16>().ok().filter(|n| *n > 0);
        if tracks.len() == 500 {
            partial = true;
            break;
        }
        tracks.push(Track {
            page,
            title,
            disc: number(disc),
            position: number(position),
            duration_ms: cells
                .iter()
                .filter_map(|cell| text(*cell, 20))
                .find_map(|cell| duration(&cell)),
            artist: credit.and_then(|col| value(&cells, col, 128)),
        });
    }
    Ok(Album {
        summary,
        tracks,
        partial,
    })
}

/// Read only explicit normal audio links exposed by a public track page.
pub fn parse_offers(html: &str, song: &SongPage) -> Result<Vec<Offer>, ParseError> {
    let doc = Html::parse_document(html);
    if doc.select(&selector("#pageContent")).next().is_none() {
        return Err(ParseError::UnexpectedMarkup);
    }
    let album_link = selector("#pageContent a[href]");
    let verified = doc.select(&album_link).any(|node| {
        let url = node
            .attr("href")
            .and_then(|href| song.url().join(href).ok());
        url.as_ref().and_then(album_slug) == Some(song.album())
    });
    if !verified {
        return Err(ParseError::UnexpectedMarkup);
    }
    let mut seen = HashSet::new();
    let mut offers: Vec<_> = doc
        .select(&selector(
            "#pageContent a[href], #pageContent audio[src], #pageContent audio source[src]",
        ))
        .filter_map(|node| {
            let value = node.attr("href").or_else(|| node.attr("src"))?;
            let url = song.url().join(value).ok()?;
            if !media_url(&url) || !song.matches_file(&url) || !seen.insert(url.clone()) {
                return None;
            }
            let format = if url.path().to_ascii_lowercase().ends_with(".flac") {
                Format::Flac
            } else {
                Format::Mp3
            };
            Some(Offer { url, format })
        })
        .take(4)
        .collect();
    offers.sort_by_key(|offer| offer.format != Format::Flac);
    Ok(offers)
}

#[cfg(test)]
mod tests;

use super::*;
use crate::{
    catalog::{
        artist_evidence::{Release, Track},
        search_key,
    },
    metadata::deezer::{DiscoveryAlbum, DiscoveryArtist},
};

impl Bandcamp {
    pub(crate) async fn artist_release_candidates(
        self: &std::sync::Arc<Self>,
        artist: &DiscoveryArtist,
    ) -> Result<Vec<DiscoveryAlbum>, MetadataError> {
        let result = self
            .discover_with_budget(
                &DiscoveryQuery {
                    scope: Scope::Artist,
                    q: None,
                    id: Some(artist.id.clone()),
                    offset: 0,
                },
                Duration::from_secs(5),
            )
            .await?;
        if result.partial || !result.artists.iter().any(|found| found.id == artist.id) {
            return Err(MetadataError::InvalidResponse);
        }
        Ok(result.albums)
    }

    pub(crate) async fn artist_release_evidence(
        &self,
        id: &str,
        owner: &DiscoveryArtist,
    ) -> Result<Option<Release>, MetadataError> {
        let location: Option<String> =
            sqlx::query_scalar("SELECT page FROM bandcamp_metadata_pages WHERE discovery_id=?")
                .bind(id)
                .fetch_optional(&self.db)
                .await?;
        let location = location.ok_or(MetadataError::InvalidResponse)?;
        let url = Url::parse(&location).map_err(|_| MetadataError::InvalidResponse)?;
        if parse::kind(&url) != Some(Entity::Album) {
            return Err(MetadataError::InvalidResponse);
        }
        let html = self.request(&url, None, BANDCAMP).await?;
        let page = parse::detail(&html, &url, Some(id))?;
        if !page.result.albums.iter().any(|album| {
            album
                .artist
                .as_ref()
                .is_some_and(|artist| artist.id == owner.id)
        }) {
            return Ok(None);
        }
        let html = std::str::from_utf8(&html).map_err(|_| MetadataError::InvalidResponse)?;
        Ok(release(html))
    }
}

fn release(html: &str) -> Option<Release> {
    use parse::{data, date, flag, text};
    let root = data(html, "data-tralbum=")?;
    let current = &root["current"];
    let rows = root["trackinfo"].as_array()?;
    let artist_name = text(&root["artist"], 128)?;
    if !(1..=100).contains(&rows.len()) {
        return None;
    }
    let mut tracks = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        let position = index as u16 + 1;
        if row["track_num"].as_u64() != Some(u64::from(position))
            || ["private", "is_draft", "unreleased_track", "is_bonus"]
                .iter()
                .any(|field| flag(&row[*field]))
        {
            return None;
        }
        let seconds = row["duration"]
            .as_f64()
            .filter(|seconds| (1.0..=1200.0).contains(seconds))?;
        let mut title = text(&row["title"], 300)?;
        let mut credits = vec![artist_name.clone()];
        if let Some(credit) = text(&row["artist"], 128) {
            // A literal credit prefix is display decoration, not a version suffix.
            if let Some((heading, title_tail)) = title.split_once(" - ") {
                if heading == credit && !title_tail.trim().is_empty() {
                    title = title_tail.trim().to_owned();
                }
            }
            credits = credit
                .split(" & ")
                .flat_map(|part| part.split(" x "))
                .map(str::to_owned)
                .collect();
            if credits
                .first()
                .is_none_or(|artist| search_key(artist) != search_key(&artist_name))
            {
                return None;
            }
        }
        tracks.push(Track {
            title,
            position: (1, position),
            duration_ms: (seconds * 1000.).round() as u64,
            credits,
            isrc: row["isrc"].as_str().map(str::to_ascii_uppercase),
        });
    }
    Some(Release {
        title: text(&current["title"], 300)?,
        // Bandcamp labels albums/EPs simply as album pages, not edition types.
        kind: "unknown".into(),
        date: current["release_date"].as_str().and_then(date),
        standard_id: current["upc"].as_str().map(str::to_owned),
        tracks,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bandcamp_uses_exact_order_and_preserves_guest_credits_without_audio_fields() {
        let album = r#"<div data-tralbum='{"artist":"Artist","current":{"title":"Album","release_date":"14 Mar 2011 00:00:00 GMT","upc":"699618592108"},"trackinfo":[{"title":"First","track_num":1,"duration":121.0},{"title":"Artist x Guest - Second (Live)","artist":"Artist x Guest","track_num":2,"duration":122.2}]}'></div>"#;
        let release = release(album).unwrap();
        assert_eq!(release.date.as_deref(), Some("2011-03-14"));
        assert_eq!(release.tracks[1].title, "Second (Live)");
        assert_eq!(release.tracks[1].credits, ["Artist", "Guest"]);
        assert_eq!(release.tracks[1].duration_ms, 122_200);
        assert!(super::release(&album.replace(r#""track_num":2"#, r#""track_num":3"#)).is_none());
        assert!(super::release(
            &album.replace(r#""track_num":2"#, r#""private":true,"track_num":2"#)
        )
        .is_none());
    }
}

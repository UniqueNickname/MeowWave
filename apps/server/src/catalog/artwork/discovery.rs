//! Descriptive matches may supply a display-only thumbnail, never a catalog link.
use super::*;
use crate::{
    catalog::search_key,
    metadata::{
        deezer::{DiscoveryQuery, DiscoveryTrack, Scope},
        resolver::title_key,
    },
};

#[derive(sqlx::FromRow)]
struct Evidence {
    title: String,
    duration_ms: i64,
    version_kind: String,
    artists: String,
}

fn select_cover(evidence: &Evidence, tracks: &[DiscoveryTrack]) -> Option<String> {
    let artists: Vec<String> = serde_json::from_str(&evidence.artists).ok()?;
    let [artist] = artists.as_slice() else {
        return None;
    };
    if !matches!(
        evidence.version_kind.as_str(),
        "master" | "original" | "unknown"
    ) {
        return None;
    }
    let duration = u64::try_from(evidence.duration_ms).ok()?;
    let mut covers = tracks
        .iter()
        .filter(|track| {
            title_key(&track.title) == title_key(&evidence.title)
                && search_key(&track.artist.name) == search_key(artist)
                && track.duration_ms.abs_diff(duration) <= 3000
        })
        .filter_map(|track| track.album.as_ref()?.artwork.clone())
        .collect::<Vec<_>>();
    covers.sort();
    covers.dedup();
    // Different editions with different covers are ambiguous.
    if covers.len() == 1 {
        covers.pop()
    } else {
        None
    }
}

pub(super) async fn recording_cover(
    catalog: &Catalog,
    headers: &HeaderMap,
    id: Uuid,
    account: &str,
) -> Result<Response, AuthFailure> {
    let Some(provider) = catalog.discovery.as_ref() else {
        return Ok(response(None, headers));
    };
    let evidence: Option<Evidence> = sqlx::query_as(
        "WITH RECURSIVE chain(id) AS (SELECT ? UNION SELECT r.merged_to FROM recordings r
           JOIN chain ON chain.id=r.id WHERE r.merged_to IS NOT NULL)
         SELECT r.title,r.duration_ms,r.version_kind,
           (SELECT json_group_array(a.name ORDER BY c.position) FROM catalog_display_credits c
              JOIN artists a ON a.id=c.artist_id WHERE c.recording_id=r.id) AS artists
         FROM recordings r WHERE r.id IN (SELECT id FROM chain)
           AND r.merged_to IS NULL AND r.duration_ms IS NOT NULL",
    )
    .bind(id.to_string())
    .fetch_optional(&catalog.database)
    .await?;
    let Some(evidence) = evidence else {
        return Ok(response(None, headers));
    };
    let artists: Vec<String> =
        serde_json::from_str(&evidence.artists).map_err(|_| AuthFailure::Unavailable)?;
    let [artist] = artists.as_slice() else {
        return Ok(response(None, headers));
    };
    if !matches!(
        evidence.version_kind.as_str(),
        "master" | "original" | "unknown"
    ) {
        return Ok(response(None, headers));
    }
    catalog
        .discovery_artwork_attempts
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(account.to_owned(), 10, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    let query = format!("{artist} {}", title_key(&evidence.title));
    let result = provider
        .discover(DiscoveryQuery {
            q: Some(query.chars().take(200).collect()),
            scope: Scope::Recording,
            id: None,
            offset: 0,
        })
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    let Some(url) = select_cover(&evidence, &result.tracks) else {
        return Ok(response(None, headers));
    };
    download_url(catalog, &url, headers).await
}

pub(super) async fn known_cover(
    catalog: &Catalog,
    headers: &HeaderMap,
    url: &str,
    account: &str,
) -> Result<Response, AuthFailure> {
    catalog
        .discovery_artwork_attempts
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(account.to_owned(), 10, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    download_url(catalog, url, headers).await
}

fn trusted_url(value: &str) -> Option<reqwest::Url> {
    let url = reqwest::Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("cdn-images.dzcdn.net")
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with("/images/")
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

async fn download_url(
    catalog: &Catalog,
    url: &str,
    headers: &HeaderMap,
) -> Result<Response, AuthFailure> {
    use meowwave_native_music::provider_registry::central::{SourceId, SourceOperation};
    if !crate::source_policy::allows_new(
        &catalog.database,
        SourceOperation::Artwork,
        SourceId::Deezer,
    )
    .await
    {
        return Ok(response(None, headers));
    }
    let Some(url) = trusted_url(url) else {
        return Ok(response(None, headers));
    };
    let mut upstream = Client::builder()
        .https_only(true)
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(|_| AuthFailure::Unavailable)?
        .get(url)
        .send()
        .await
        .map_err(|_| AuthFailure::Unavailable)?;
    if !upstream.status().is_success()
        || upstream
            .content_length()
            .is_some_and(|size| size > MAX_RESPONSE as u64)
    {
        return Err(AuthFailure::Unavailable);
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = upstream
        .chunk()
        .await
        .map_err(|_| AuthFailure::Unavailable)?
    {
        if chunk.len() > MAX_RESPONSE.saturating_sub(bytes.len()) {
            return Err(AuthFailure::Unavailable);
        }
        bytes.extend_from_slice(&chunk);
    }
    let image = tokio::task::spawn_blocking(move || thumbnail(bytes))
        .await
        .map_err(|_| AuthFailure::Unavailable)??;
    Ok(response(Some(image), headers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryArtist};

    #[test]
    fn known_cover_accepts_only_the_provider_cdn() {
        assert!(trusted_url("https://cdn-images.dzcdn.net/images/cover/a.jpg").is_some());
        assert!(trusted_url("https://cdn-images.dzcdn.net.evil.example/images/a.jpg").is_none());
        assert!(trusted_url("http://cdn-images.dzcdn.net/images/a.jpg").is_none());
        assert!(trusted_url("https://cdn-images.dzcdn.net:8443/images/a.jpg").is_none());
    }

    #[test]
    fn cover_requires_matching_artist_title_duration_and_unambiguous_edition() {
        let evidence = Evidence {
            title: "Song".into(),
            duration_ms: 180000,
            version_kind: "original".into(),
            artists: "[\"Artist\"]".into(),
        };
        let artist = DiscoveryArtist {
            id: "1".into(),
            name: "Artist".into(),
            artwork: None,
            release_count: None,
        };
        let track = DiscoveryTrack {
            id: "2".into(),
            title: "Song".into(),
            artist: artist.clone(),
            contributors: None,
            album: Some(DiscoveryAlbum {
                id: "3".into(),
                title: "Album".into(),
                artist: Some(artist),
                artwork: Some("https://cdn-images.dzcdn.net/images/cover/a.jpg".into()),
                release_date: None,
                release_type: None,
            }),
            duration_ms: 180000,
            explicit: None,
            search_aliases: None,
        };
        assert!(select_cover(&evidence, std::slice::from_ref(&track)).is_some());
        let mut wrong = track.clone();
        wrong.duration_ms += 20000;
        assert!(select_cover(&evidence, &[wrong]).is_none());
        let mut other = track.clone();
        other.album.as_mut().unwrap().artwork =
            Some("https://cdn-images.dzcdn.net/images/cover/b.jpg".into());
        assert!(select_cover(&evidence, &[track, other]).is_none());
    }
}

//! Descriptive matches may supply a display-only thumbnail, never a catalog link.
use super::*;
pub(in crate::catalog) mod release_cover;
use crate::{
    catalog::search_key,
    metadata::{
        deezer::{DiscoveryQuery, DiscoveryTrack, Scope},
        identity::{Entity, ExternalKey},
        resolver::title_key,
    },
};

#[derive(sqlx::FromRow)]
struct Evidence {
    title: String,
    duration_ms: i64,
    version_kind: String,
    artists: String,
    deezer_artist_id: Option<String>,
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
    let artist_id = ExternalKey::deezer(Entity::Artist, evidence.deezer_artist_id.as_deref()?)?;
    let duration = u64::try_from(evidence.duration_ms).ok()?;
    let mut covers = tracks
        .iter()
        .filter(|track| {
            title_key(&track.title) == title_key(&evidence.title)
                && track.artist.id == artist_id.id()
                && search_key(&track.artist.name) == search_key(artist)
                && track.duration_ms.abs_diff(duration) <= 3000
        })
        .filter_map(|track| {
            let album = track.album.as_ref()?;
            let key = ExternalKey::deezer(Entity::Release, &album.id)?;
            let url = album.artwork.as_deref().and_then(trusted_cover_url)?;
            Some((key.id().to_owned(), url.to_string()))
        })
        .collect::<Vec<_>>();
    covers.sort();
    covers.dedup();
    // Different editions with different covers are ambiguous.
    if covers.len() == 1 {
        covers.pop().map(|(_, url)| url)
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
    if !crate::metadata::source::DEEZER_ARTWORK
        .permitted(&catalog.database)
        .await
        || !crate::metadata::source::DEEZER
            .permitted(&catalog.database)
            .await
    {
        return Ok(response(None, headers));
    }
    let Some(provider) = catalog.discovery.as_ref() else {
        return Ok(response(None, headers));
    };
    let evidence: Option<Evidence> = sqlx::query_as(
        "WITH RECURSIVE chain(id) AS (SELECT ? UNION SELECT r.merged_to FROM recordings r
           JOIN chain ON chain.id=r.id WHERE r.merged_to IS NOT NULL)
         SELECT r.title,r.duration_ms,r.version_kind,
           (SELECT json_group_array(a.name ORDER BY c.position) FROM catalog_display_credits c
              JOIN artists a ON a.id=c.artist_id WHERE c.recording_id=r.id) AS artists,
           (SELECT d.discovery_id FROM catalog_display_credits c
              LEFT JOIN discovery_artist_identities d ON d.artist_id=c.artist_id
              WHERE c.recording_id=r.id ORDER BY c.position LIMIT 1) AS deezer_artist_id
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
    ) || evidence
        .deezer_artist_id
        .as_deref()
        .and_then(|id| ExternalKey::deezer(Entity::Artist, id))
        .is_none()
    {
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
    let Some(url) = trusted_cover_url(&url) else {
        return Ok(response(None, headers));
    };
    Ok(response(download_url(catalog, url).await?, headers))
}

pub(super) async fn known_cover(
    catalog: &Catalog,
    headers: &HeaderMap,
    url: &str,
    account: &str,
) -> Result<Response, AuthFailure> {
    let Some(url) = trusted_cover_url(url)
        .or_else(|| meowwave_native_music::netease_artwork::cover_url(url))
        .or_else(|| meowwave_native_music::bandcamp_artwork::cover_url(url))
        .or_else(|| meowwave_native_music::monochrome_artwork::cover_url(url))
        .or_else(|| {
            reqwest::Url::parse(url)
                .ok()
                .filter(meowwave_native_music::khinsider::artwork_url)
        })
    else {
        return Ok(response(None, headers));
    };
    Ok(response(
        fetch_bound_cover(catalog, url, account).await?,
        headers,
    ))
}

pub(super) async fn fetch_bound_cover(
    catalog: &Catalog,
    url: reqwest::Url,
    account: &str,
) -> Result<Option<Image>, AuthFailure> {
    if !source_for_url(&url).permitted(&catalog.database).await {
        return Ok(None);
    }
    catalog
        .discovery_artwork_attempts
        .lock()
        .map_err(|_| AuthFailure::Unavailable)?
        .consume(account.to_owned(), 10, Duration::from_secs(60))
        .map_err(AuthFailure::RateLimited)?;
    download_url(catalog, url).await
}

pub(in crate::catalog) fn trusted_cover_url(value: &str) -> Option<reqwest::Url> {
    trusted_dzcdn(value, "/images/cover/")
}

pub(in crate::catalog) fn trusted_artist_url(value: &str) -> Option<reqwest::Url> {
    trusted_dzcdn(value, "/images/artist/")
}

fn trusted_dzcdn(value: &str, path: &str) -> Option<reqwest::Url> {
    if value.len() > 1024 {
        return None;
    }
    let url = reqwest::Url::parse(value).ok()?;
    (url.scheme() == "https"
        && url.host_str() == Some("cdn-images.dzcdn.net")
        && url.port_or_known_default() == Some(443)
        && url.username().is_empty()
        && url.password().is_none()
        && url.path().starts_with(path)
        && url.query().is_none()
        && url.fragment().is_none())
    .then_some(url)
}

fn source_for_url(url: &reqwest::Url) -> crate::metadata::source::NetworkSource {
    use crate::metadata::source::{
        BANDCAMP_ARTWORK, DEEZER_ARTWORK, KHINSIDER_ARTWORK, MONOCHROME_ARTWORK, NETEASE_ARTWORK,
    };
    if meowwave_native_music::netease_artwork::cover_url(url.as_str()).is_some() {
        NETEASE_ARTWORK
    } else if meowwave_native_music::bandcamp_artwork::cover_url(url.as_str()).is_some() {
        BANDCAMP_ARTWORK
    } else if meowwave_native_music::monochrome_artwork::cover_url(url.as_str()).is_some() {
        MONOCHROME_ARTWORK
    } else if meowwave_native_music::khinsider::artwork_url(url) {
        KHINSIDER_ARTWORK
    } else {
        DEEZER_ARTWORK
    }
}

async fn download_url(catalog: &Catalog, url: reqwest::Url) -> Result<Option<Image>, AuthFailure> {
    if !source_for_url(&url).permitted(&catalog.database).await {
        return Ok(None);
    }
    let url = if meowwave_native_music::netease_artwork::cover_url(url.as_str()).is_some() {
        meowwave_native_music::netease_artwork::thumbnail_url(url)
    } else {
        url
    };
    let mut upstream = meowwave_native_music::http_builder()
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
    if matches!(upstream.status(), StatusCode::NOT_FOUND | StatusCode::GONE) {
        return Ok(None);
    }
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
    Ok(Some(image))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::metadata::deezer::{DiscoveryAlbum, DiscoveryArtist};

    #[test]
    fn known_cover_accepts_only_the_provider_cdn() {
        assert!(trusted_cover_url("https://cdn-images.dzcdn.net/images/cover/a.jpg").is_some());
        assert!(
            trusted_cover_url("https://cdn-images.dzcdn.net.evil.example/images/a.jpg").is_none()
        );
        assert!(trusted_cover_url("http://cdn-images.dzcdn.net/images/a.jpg").is_none());
        assert!(trusted_cover_url("https://cdn-images.dzcdn.net:8443/images/a.jpg").is_none());
    }

    #[test]
    fn cover_requires_matching_artist_title_duration_and_unambiguous_edition() {
        let evidence = Evidence {
            title: "Song".into(),
            duration_ms: 180000,
            version_kind: "original".into(),
            artists: "[\"Artist\"]".into(),
            deezer_artist_id: Some("1".into()),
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
                import_track_count: None,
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
        let mut same_name = track.clone();
        same_name.artist.id = "99".into();
        assert!(select_cover(&evidence, &[same_name]).is_none());
        let mut other = track.clone();
        other.album.as_mut().unwrap().id = "9".into();
        assert!(select_cover(&evidence, &[track, other]).is_none());
    }
}

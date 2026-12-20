use super::{
    album_page,
    catalog::{parse_album, parse_search, Track},
    search_page, BrowserlessCatalog, SongPage,
};
use crate::{ExternalTrack, MusicError, MusicProvider};

fn to_track(track: Track) -> Option<ExternalTrack> {
    let duration_ms = u64::from(track.duration_ms?);
    let artists: Vec<_> = track.artist.into_iter().collect();
    Some(ExternalTrack {
        provider: MusicProvider::Khinsider,
        external_id: track.page.key(),
        title: track.title,
        channel: None,
        artists,
        duration_ms: Some(duration_ms),
    })
}

fn normalized(value: &str) -> String {
    use unicode_normalization::UnicodeNormalization;
    value
        .nfkc()
        .flat_map(char::to_lowercase)
        .filter(|c| c.is_alphanumeric())
        .collect()
}

pub(super) async fn find(
    client: &BrowserlessCatalog,
    query: &str,
    titles: &[String],
) -> Result<Vec<ExternalTrack>, MusicError> {
    if let Some(song) = query
        .strip_prefix("kh-t-")
        .and_then(SongPage::from_key)
        .or_else(|| SongPage::from_key(query))
    {
        let album = album_page(song.album()).ok_or(MusicError::InvalidQuery)?;
        let html = client.get_page(album.clone()).await?;
        let parsed = parse_album(&html, &album).map_err(|_| MusicError::ProviderFailed)?;
        return Ok(parsed
            .tracks
            .into_iter()
            .filter(|track| track.page == song)
            .filter_map(to_track)
            .collect());
    }
    let url = search_page(query).ok_or(MusicError::InvalidQuery)?;
    let html = client.get_page(url.clone()).await?;
    let albums = parse_search(&html, &url).map_err(|_| MusicError::ProviderFailed)?;
    let terms: Vec<_> = titles
        .iter()
        .map(|value| normalized(value))
        .filter(|value| !value.is_empty())
        .collect();
    let whole = normalized(query);
    let mut result = Vec::new();
    let mut failure = None;
    for hit in albums.into_iter().take(3) {
        let Some(page) = album_page(&hit.slug) else {
            continue;
        };
        match client.get_page(page.clone()).await {
            Ok(html) => {
                let album = parse_album(&html, &page).map_err(|_| MusicError::ProviderFailed)?;
                result.extend(
                    album
                        .tracks
                        .into_iter()
                        .filter(|track| {
                            let title = normalized(&track.title);
                            !title.is_empty()
                                && if terms.is_empty() {
                                    normalized(&hit.title) == whole || whole.ends_with(&title)
                                } else {
                                    terms.contains(&title)
                                }
                        })
                        .filter_map(to_track)
                        .take(12),
                );
            }
            Err(error @ (MusicError::DiscoveryBusy | MusicError::ProviderUnavailable)) => {
                failure = Some(error);
                break;
            }
            Err(error) => failure = Some(error),
        }
    }
    if result.is_empty() {
        if let Some(error) = failure {
            return Err(error);
        }
    }
    Ok(result)
}

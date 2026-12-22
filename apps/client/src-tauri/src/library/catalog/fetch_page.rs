use reqwest::{Client, Url};

use super::{
    AuthError, CatalogEntry, CatalogFilter, CatalogPage, CatalogView, Recording, Release, PAGE_SIZE,
};
use crate::auth::api::send_json_bounded;
use crate::auth::endpoint;

const CATALOG_RESPONSE_LIMIT: usize = 512 * 1024;

pub(super) async fn fetch_page(
    http: &Client,
    view: &CatalogView,
    url: &Url,
    access: &str,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let request = http.get(url.clone()).bearer_auth(access);
    match view {
        CatalogView::Recent | CatalogView::Release { .. } => {
            let (page, release) = tokio::join!(
                send_json_bounded::<CatalogPage<Recording>>(request, CATALOG_RESPONSE_LIMIT),
                async {
                    if matches!(view, CatalogView::Release { .. })
                        && !url.query_pairs().any(|(key, _)| key == "cursor")
                    {
                        let mut header = url.clone();
                        header.path_segments_mut().ok()?.pop();
                        header.set_query(None);
                        return send_json_bounded(
                            http.get(header).bearer_auth(access),
                            CATALOG_RESPONSE_LIMIT,
                        )
                        .await
                        .ok();
                    }
                    None
                }
            );
            let page = page?;
            Ok(CatalogPage {
                items: page.items.into_iter().map(CatalogEntry::from).collect(),
                next_cursor: page.next_cursor,
                release,
                cached: false,
                likes_pending: false,
            })
        }
        CatalogView::Artist { .. } => {
            let page: CatalogPage<Release> =
                send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await?;
            Ok(CatalogPage {
                items: page
                    .items
                    .into_iter()
                    .map(|release| CatalogEntry::Release { release })
                    .collect(),
                next_cursor: page.next_cursor,
                release: None,
                cached: false,
                likes_pending: false,
            })
        }
        CatalogView::Liked | CatalogView::SavedAlbums | CatalogView::OfflineArtistAlbums { .. } => {
            Err(AuthError::ValidationFailed)
        }
        CatalogView::Search { .. } => send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await,
    }
}

pub(super) fn page_url(
    base: &Url,
    view: &CatalogView,
    cursor: Option<&str>,
) -> Result<Url, AuthError> {
    let mut url = match view {
        CatalogView::Recent => endpoint(base, "v1/catalog/recordings")?,
        CatalogView::Liked | CatalogView::SavedAlbums | CatalogView::OfflineArtistAlbums { .. } => {
            return Err(AuthError::ValidationFailed)
        }
        CatalogView::Artist { id } => endpoint(base, &format!("v1/catalog/artists/{id}/releases"))?,
        CatalogView::Release { id } => {
            endpoint(base, &format!("v1/catalog/releases/{id}/recordings"))?
        }
        CatalogView::Search { query, filter } => {
            let query = query.trim();
            if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
                return Err(AuthError::ValidationFailed);
            }
            let mut url = endpoint(base, "v1/catalog/search")?;
            url.query_pairs_mut()
                .append_pair("q", query)
                .append_pair("exact", "true");
            if let Some(filter) = filter {
                let kind = match filter {
                    CatalogFilter::Recording => "recording",
                    CatalogFilter::Artist => "artist",
                    CatalogFilter::Release => "release",
                };
                url.query_pairs_mut().append_pair("kind", kind);
            }
            url
        }
    };
    url.query_pairs_mut()
        .append_pair("limit", &PAGE_SIZE.to_string());
    if let Some(cursor) = cursor {
        url.query_pairs_mut().append_pair("cursor", cursor);
    }
    Ok(url)
}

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
                snapshot_status: None,
                suggested_query: None,
                catalog_entity: None,
                device_snapshot: false,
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
                snapshot_status: None,
                suggested_query: None,
                catalog_entity: None,
                device_snapshot: false,
            })
        }
        CatalogView::Liked | CatalogView::SavedAlbums | CatalogView::OfflineArtistAlbums { .. } => {
            Err(AuthError::ValidationFailed)
        }
        CatalogView::LocalEntity { .. } => send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await,
        CatalogView::Search { .. } => {
            let page = send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await;
            if url.query_pairs().any(|(k, _)| k == "local")
                && matches!(page, Err(AuthError::ValidationFailed))
            {
                // Backward compatibility with a server that does not know local=true.
                let query: Vec<_> = url
                    .query_pairs()
                    .filter(|(k, _)| k != "local")
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let mut legacy = url.clone();
                legacy.query_pairs_mut().clear().extend_pairs(query);
                return send_json_bounded(
                    http.get(legacy).bearer_auth(access),
                    CATALOG_RESPONSE_LIMIT,
                )
                .await;
            }
            page
        }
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
        CatalogView::LocalEntity { scope, id } => {
            if id.len() != 22 || !id.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
                return Err(AuthError::ValidationFailed);
            }
            let kind = match scope {
                CatalogFilter::Artist => "artist",
                CatalogFilter::Release => "release",
                CatalogFilter::Recording => "recording",
            };
            endpoint(base, &format!("v1/catalog/local/{kind}/{id}"))?
        }
        CatalogView::Search {
            query,
            filter,
            seed,
        } => {
            let query = query.trim();
            if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
                return Err(AuthError::ValidationFailed);
            }
            let mut url = endpoint(base, "v1/catalog/search")?;
            url.query_pairs_mut().append_pair("q", query);
            if *seed == Some(true) {
                url.query_pairs_mut().append_pair("local", "true");
            }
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

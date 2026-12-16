use reqwest::{Client, Url};

use super::{AuthError, CatalogEntry, CatalogPage, CatalogView, Recording, Release};
use crate::auth::api::send_json_bounded;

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
                    if matches!(view, CatalogView::Release { .. }) {
                        if !url.query_pairs().any(|(key, _)| key == "cursor") {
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
        CatalogView::Liked | CatalogView::SavedAlbums => Err(AuthError::ValidationFailed),
        CatalogView::Search { .. } => send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await,
    }
}

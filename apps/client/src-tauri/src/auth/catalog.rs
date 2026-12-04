use reqwest::{Client, Url};
use serde::{Deserialize, Serialize};
use tauri::State;
use uuid::Uuid;

use super::{api::send_json_bounded, endpoint, AuthClient, AuthError};

const CATALOG_RESPONSE_LIMIT: usize = 512 * 1024;

#[derive(Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum CatalogView {
    Recent,
    Search {
        query: String,
        filter: Option<CatalogFilter>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CatalogFilter {
    Recording,
    Artist,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Artist {
    id: Uuid,
    name: String,
}

#[derive(Deserialize, Serialize)]
pub(crate) struct Recording {
    id: Uuid,
    title: String,
    artists: Vec<Artist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<u64>,
    version_kind: String,
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum CatalogEntry {
    Recording { recording: Recording },
    Artist { artist: Artist },
}

#[derive(Deserialize, Serialize)]
pub(crate) struct CatalogPage<T> {
    items: Vec<T>,
    next_cursor: Option<String>,
}

#[tauri::command]
pub(crate) async fn catalog_page(
    state: State<'_, AuthClient>,
    view: CatalogView,
    cursor: Option<String>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let mut current = state.session.lock().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    let url = page_url(&session.origin, &view, cursor.as_deref())?;
    match fetch_page(&state.http, &view, &url, &session.access).await {
        Err(AuthError::AuthSessionExpired) => {
            session.rotate(&state.http, &state.data_root).await?;
            fetch_page(&state.http, &view, &url, &session.access).await
        }
        result => result,
    }
}

fn page_url(base: &Url, view: &CatalogView, cursor: Option<&str>) -> Result<Url, AuthError> {
    if cursor.is_some_and(|cursor| cursor.len() > 4096) {
        return Err(AuthError::ValidationFailed);
    }
    let mut url = match view {
        CatalogView::Recent => endpoint(base, "v1/catalog/recordings")?,
        CatalogView::Search { query, filter } => {
            let query = query.trim();
            if !(1..=200).contains(&query.chars().count()) || query.chars().any(char::is_control) {
                return Err(AuthError::ValidationFailed);
            }
            let mut url = endpoint(base, "v1/catalog/search")?;
            url.query_pairs_mut().append_pair("q", query);
            if let Some(filter) = filter {
                let kind = match filter {
                    CatalogFilter::Recording => "recording",
                    CatalogFilter::Artist => "artist",
                };
                url.query_pairs_mut().append_pair("kind", kind);
            }
            url
        }
    };
    url.query_pairs_mut().append_pair("limit", "10");
    if let Some(cursor) = cursor {
        url.query_pairs_mut().append_pair("cursor", cursor);
    }
    Ok(url)
}

async fn fetch_page(
    http: &Client,
    view: &CatalogView,
    url: &Url,
    access: &str,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    let request = http.get(url.clone()).bearer_auth(access);
    match view {
        CatalogView::Recent => {
            let page: CatalogPage<Recording> =
                send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await?;
            Ok(CatalogPage {
                items: page
                    .items
                    .into_iter()
                    .map(|recording| CatalogEntry::Recording { recording })
                    .collect(),
                next_cursor: page.next_cursor,
            })
        }
        CatalogView::Search { .. } => send_json_bounded(request, CATALOG_RESPONSE_LIMIT).await,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_search_terms_and_cursors_inside_their_query_parameters() {
        let base = Url::parse("https://server.example.test/library/").unwrap();
        let view = CatalogView::Search {
            query: "Луна & kind=recording#".to_owned(),
            filter: Some(CatalogFilter::Artist),
        };
        let url = page_url(&base, &view, Some("cursor&limit=250")).unwrap();
        assert_eq!(url.path(), "/library/v1/catalog/search");
        assert_eq!(
            url.query_pairs().collect::<Vec<_>>(),
            [
                ("q".into(), "Луна & kind=recording#".into()),
                ("kind".into(), "artist".into()),
                ("limit".into(), "10".into()),
                ("cursor".into(), "cursor&limit=250".into())
            ]
        );
    }
}

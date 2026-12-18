use super::{CatalogEntry, CatalogPage};
use crate::{
    auth::{AuthClient, AuthError, Session},
    library::profile_db::open_offline_database,
};
use reqwest::Url;

// Store only authenticated, bounded catalogue responses in the current profile.
// The full release sync projection is independent of this read-through cache.
pub(super) async fn with_cache(
    state: &AuthClient,
    session: &Session,
    url: &Url,
    result: Result<CatalogPage<CatalogEntry>, AuthError>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    match result {
        Ok(page) => {
            if let Ok(payload) = serde_json::to_string(&page) {
                store_payload(state, session, url, &payload).await;
            }
            Ok(page)
        }
        Err(error) if error.permits_offline_fallback() => {
            let payload = read_payload(state, session, url).await?;
            let mut page: CatalogPage<CatalogEntry> = serde_json::from_str(&payload.ok_or(error)?)
                .map_err(|_| AuthError::SyncStorageUnavailable)?;
            page.cached = true;
            Ok(page)
        }
        Err(error) => Err(error),
    }
}

// Explicit cache reads never make an HTTP request, including subsequent pages.
pub(super) async fn local_page(
    state: &AuthClient,
    view: &super::CatalogView,
    cursor: Option<&str>,
) -> Result<CatalogPage<CatalogEntry>, AuthError> {
    if !matches!(
        view,
        super::CatalogView::Release { .. } | super::CatalogView::LocalEntity { .. }
    ) || cursor.is_some_and(|value| value.len() > 4096)
    {
        return Err(AuthError::ValidationFailed);
    }
    let current = state.lock_session().await;
    let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
    if matches!(view, super::CatalogView::Release { .. }) {
        if let Some(local) = cursor.and_then(|value| value.strip_prefix("release-cache:")) {
            return super::release_projection::read(state, session, view, Some(local)).await;
        }
        if cursor.is_none() {
            if let Ok(page) = super::release_projection::read(state, session, view, None).await {
                if !page.items.is_empty() {
                    return Ok(page);
                }
            }
        }
    }
    let url = super::page_url(&session.origin, view, cursor)?;
    let mut page = with_cache(state, session, &url, Err(AuthError::ServerUnreachable)).await?;
    if let Ok(mut database) = open_offline_database(state, session).await {
        let _ = super::attach_local_info(&mut database, session.device, &mut page.items).await;
    }
    Ok(page)
}

pub(super) async fn read_payload(
    state: &AuthClient,
    session: &Session,
    url: &Url,
) -> Result<Option<String>, AuthError> {
    let mut db = open_offline_database(state, session).await?;
    sqlx::query_scalar("SELECT payload FROM local_release_pages WHERE page_url = ?")
        .bind(url.as_str())
        .fetch_optional(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)
}

pub(super) async fn store_payload(state: &AuthClient, session: &Session, url: &Url, payload: &str) {
    if let Ok(mut db) = open_offline_database(state, session).await {
        let _ = sqlx::query(
            "INSERT INTO local_release_pages VALUES (?, ?, unixepoch())
             ON CONFLICT(page_url) DO UPDATE SET
                payload = excluded.payload, observed_at = excluded.observed_at",
        )
        .bind(url.as_str())
        .bind(payload)
        .execute(&mut db)
        .await;
        let _ = sqlx::query(
            "DELETE FROM local_release_pages WHERE page_url IN (
                 SELECT page_url FROM local_release_pages
                 ORDER BY observed_at DESC, page_url LIMIT -1 OFFSET 200
             )",
        )
        .execute(&mut db)
        .await;
    }
}

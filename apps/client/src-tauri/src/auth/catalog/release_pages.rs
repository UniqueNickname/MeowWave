use super::{CatalogEntry, CatalogPage};
use crate::auth::{sync_snapshot::open_offline_database, AuthClient, AuthError, Session};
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
            if let (Ok(mut db), Ok(payload)) = (
                open_offline_database(state, session).await,
                serde_json::to_string(&page),
            ) {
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
            Ok(page)
        }
        Err(error) if error.permits_offline_fallback() => {
            let mut db = open_offline_database(state, session).await?;
            let payload: Option<String> =
                sqlx::query_scalar("SELECT payload FROM local_release_pages WHERE page_url = ?")
                    .bind(url.as_str())
                    .fetch_optional(&mut db)
                    .await
                    .map_err(|_| AuthError::SyncStorageUnavailable)?;
            let mut page: CatalogPage<CatalogEntry> =
                serde_json::from_str(&payload.ok_or(error)?)
                    .map_err(|_| AuthError::SyncStorageUnavailable)?;
            page.cached = true;
            Ok(page)
        }
        Err(error) => Err(error),
    }
}

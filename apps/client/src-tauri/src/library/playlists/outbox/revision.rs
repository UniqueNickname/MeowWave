use sqlx::SqliteConnection;

use super::{cache, AuthError};

pub(in crate::library::playlists::outbox) async fn known_playlist_revision(
    database: &mut SqliteConnection,
    id: &str,
    cached_revision: i64,
) -> Result<i64, AuthError> {
    sqlx::query_scalar("SELECT max(?, coalesce(max(confirmed_revision), 0)) FROM outbox
        WHERE entity_id = ? AND kind IN ('playlist_edit', 'playlist_item') AND state = 'acknowledged'")
        .bind(cached_revision).bind(id).fetch_one(database).await.map_err(cache::storage_error)
}

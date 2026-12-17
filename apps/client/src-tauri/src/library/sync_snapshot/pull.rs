use crate::library::playlists::read_versioned_items;
use serde_json::json;

use super::*;

#[derive(Deserialize)]
struct Page {
    items: Vec<Change>,
    next_cursor: String,
    has_more: bool,
}

#[derive(Deserialize)]
pub(super) struct Change {
    pub(super) seq: i64,
    pub(super) scope: String,
    pub(super) kind: String,
    pub(super) entity_id: Uuid,
    pub(super) version: i64,
    pub(super) action: String,
    pub(super) payload: Option<Map<String, Value>>,
}

pub(super) struct Update {
    kind: String,
    id: Uuid,
    key: String,
    version: i64,
    payload: Option<String>,
    expected_items: usize,
    positions: Vec<(Uuid, String)>,
}

impl Update {
    pub(super) fn from_change(change: Change) -> Result<Self, AuthError> {
        if change.version < 1
            || !matches!(
                (change.scope.as_str(), change.kind.as_str()),
                ("catalog", "recording" | "recording_redirect" | "release")
                    | (
                        "personal",
                        "playlist" | "like" | "availability" | "save_album" | "follow_artist"
                    )
            )
        {
            return Err(AuthError::UnexpectedResponse);
        }
        let (payload, expected_items, key) = match (change.action.as_str(), change.payload) {
            ("upsert", Some(payload)) => {
                let key = upsert_key(&change.kind, change.entity_id, change.version, &payload)?;
                let count = if change.kind == "playlist" {
                    if payload.get("revision").and_then(Value::as_i64) != Some(change.version) {
                        return Err(AuthError::UnexpectedResponse);
                    }
                    let count = payload
                        .get("item_count")
                        .and_then(Value::as_u64)
                        .filter(|count| *count <= u64::from(MAX_ROWS))
                        .ok_or(AuthError::UnexpectedResponse)?;
                    count as usize
                } else {
                    0
                };
                (
                    Some(
                        serde_json::to_string(&payload)
                            .map_err(|_| AuthError::UnexpectedResponse)?,
                    ),
                    count,
                    key,
                )
            }
            ("delete", _)
                if !matches!(
                    change.kind.as_str(),
                    "like" | "availability" | "save_album" | "follow_artist"
                ) =>
            {
                (None, 0, change.entity_id.to_string())
            }
            _ => return Err(AuthError::UnexpectedResponse),
        };
        Ok(Self {
            kind: change.kind,
            id: change.entity_id,
            key,
            version: change.version,
            payload,
            expected_items,
            positions: Vec::new(),
        })
    }

    async fn read_positions(
        &mut self,
        state: &AuthClient,
        origin: &Url,
        account: Uuid,
    ) -> Result<(), AuthError> {
        let mut cursor: Option<String> = None;
        while self.positions.len() < self.expected_items {
            let page = {
                let mut current = state.lock_session().await;
                let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
                require_profile(session, origin, account)?;
                read_versioned_items(state, session, self.id, self.version, cursor.as_deref(), 25)
                    .await?
            };
            if page.items.is_empty()
                || self.positions.len() + page.items.len() > self.expected_items
            {
                return Err(AuthError::UnexpectedResponse);
            }
            for item in page.items {
                if item.position != self.positions.len() as u64 {
                    return Err(AuthError::UnexpectedResponse);
                }
                let payload = json!({
                    "id": item.id, "playlist_id": self.id, "recording_id": item.recording_id, "position": item.position,
                }).to_string();
                self.positions.push((item.id, payload));
            }
            if (self.positions.len() < self.expected_items) != page.next_cursor.is_some()
                || page
                    .next_cursor
                    .as_ref()
                    .is_some_and(|next| !valid_cursor(next) || cursor.as_ref() == Some(next))
            {
                return Err(AuthError::UnexpectedResponse);
            }
            cursor = page.next_cursor;
        }
        Ok(())
    }
}

pub(super) async fn sync(
    state: &AuthClient,
    database: &mut SqliteConnection,
    origin: &Url,
    account: Uuid,
    mut cursor: String,
) -> Result<(), AuthError> {
    let mut last_seq = 0;
    loop {
        let page: Page = {
            let mut profile = {
                let current = state.lock_session().await;
                let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
                require_profile(session, origin, account)?;
                super::super::api::ReadProfile::new(session)
            };
            profile
                .request_sync(state, "v1/sync/pull", RESPONSE_LIMIT, |mut url| {
                    url.query_pairs_mut()
                        .append_pair("cursor", &cursor)
                        .append_pair("limit", &PAGE_SIZE.to_string())
                        .append_pair("include_likes", "true")
                        .append_pair("include_availability", "true")
                        .append_pair("include_releases", "true");
                    state.http.get(url)
                })
                .await?
        };
        if page.items.len() > PAGE_SIZE
            || !valid_cursor(&page.next_cursor)
            || (page.has_more && (page.items.is_empty() || page.next_cursor == cursor))
        {
            return Err(AuthError::UnexpectedResponse);
        }
        let mut updates = Vec::with_capacity(page.items.len());
        for change in page.items {
            if change.seq <= last_seq {
                return Err(AuthError::UnexpectedResponse);
            }
            last_seq = change.seq;
            updates.push(Update::from_change(change)?);
        }
        // Only the last revision of a playlist on this page is still readable.
        let mut seen = std::collections::HashSet::new();
        updates.reverse();
        updates.retain(|update| update.kind != "playlist" || seen.insert(update.id));
        updates.reverse();
        if updates
            .iter()
            .map(|update| update.expected_items)
            .sum::<usize>()
            > MAX_ROWS as usize
        {
            return Err(AuthError::SyncConflict);
        }
        for update in &mut updates {
            update.read_positions(state, origin, account).await?;
        }
        {
            let current = state.lock_session().await;
            require_profile(
                current.as_ref().ok_or(AuthError::AuthSessionExpired)?,
                origin,
                account,
            )?;
            apply(database, &cursor, &page.next_cursor, &updates).await?;
        }
        if !page.has_more {
            return Ok(());
        }
        cursor = page.next_cursor;
    }
}

pub(super) async fn apply(
    database: &mut SqliteConnection,
    cursor: &str,
    next_cursor: &str,
    updates: &[Update],
) -> Result<(), AuthError> {
    let mut transaction = database.begin().await.map_err(storage_error)?;
    for update in updates {
        let id = &update.key;
        if update.kind == "playlist" {
            sqlx::query("DELETE FROM cached_entities WHERE kind = 'playlist_item' AND json_extract(payload, '$.playlist_id') = ?")
                .bind(id).execute(&mut *transaction).await.map_err(storage_error)?;
            if update.positions.len() != update.expected_items {
                return Err(AuthError::UnexpectedResponse);
            }
            for (id, payload) in &update.positions {
                sqlx::query("INSERT INTO cached_entities VALUES ('playlist_item', ?, ?, ?)")
                    .bind(id.to_string())
                    .bind(update.version)
                    .bind(payload)
                    .execute(&mut *transaction)
                    .await
                    .map_err(storage_error)?;
            }
        }
        if let Some(payload) = &update.payload {
            if let Some(previous_kind) = match update.kind.as_str() {
                "recording" => Some("recording_redirect"),
                "recording_redirect" => Some("recording"),
                _ => None,
            } {
                sqlx::query("DELETE FROM cached_entities WHERE kind = ? AND entity_id = ?")
                    .bind(previous_kind)
                    .bind(id)
                    .execute(&mut *transaction)
                    .await
                    .map_err(storage_error)?;
            }
            sqlx::query("INSERT INTO cached_entities VALUES (?, ?, ?, ?)
                         ON CONFLICT(kind, entity_id) DO UPDATE SET version = excluded.version, payload = excluded.payload")
                .bind(&update.kind).bind(id).bind(update.version).bind(payload)
                .execute(&mut *transaction).await.map_err(storage_error)?;
        } else {
            sqlx::query("DELETE FROM cached_entities WHERE kind = ? AND entity_id = ?")
                .bind(&update.kind)
                .bind(id)
                .execute(&mut *transaction)
                .await
                .map_err(storage_error)?;
        }
    }
    let checkpoint = sqlx::query(
        "UPDATE sync_state SET cursor = ?, written_at = CAST(unixepoch('subsec') * 1000 AS INTEGER)
         WHERE scope = 'library' AND include_likes = 1 AND include_availability = 1 AND include_releases = 1 AND cursor = ?",
    )
    .bind(next_cursor)
    .bind(cursor)
    .execute(&mut *transaction)
    .await
    .map_err(storage_error)?;
    if checkpoint.rows_affected() != 1 {
        return Err(AuthError::SyncConflict);
    }
    outbox::prune_confirmed(&mut transaction).await?;
    transaction.commit().await.map_err(storage_error)
}

fn storage_error(_: sqlx::Error) -> AuthError {
    AuthError::SyncStorageUnavailable
}

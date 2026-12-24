//! Native resumable account snapshot, incremental pull, and receipt replay.
//! One bounded step per call; SQLite advances the checkpoint atomically.
use super::{
    models::Session, AccountCore, AccountError, AccountFile, AccountIo, HttpReply, Result,
};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use url::Url;
use uuid::Uuid;
use zeroize::Zeroizing;

mod browse;
#[cfg(target_os = "android")]
pub(crate) use browse::{ArtworkKind, Browse};
#[cfg(any(target_os = "android", test))]
mod background;
mod mutations;
mod outbox;
mod personal;
#[cfg(target_os = "android")]
pub(crate) use mutations::{
    CollectionKind, ConflictStream, Conflicts, PlaylistList, PlaylistMutation, PlaylistView,
};
#[cfg(target_os = "android")]
pub(crate) use personal::Personal;
mod reads;
mod rows;
#[cfg(target_os = "android")]
pub(crate) use outbox::LikeView;
#[cfg(target_os = "android")]
pub(crate) use reads::{
    CatalogKind, CatalogPage, CollectionPage, LibraryCollection, RecordingView,
};
use rows::{valid_cursor, Change, Row};

const MAX_ROWS: u64 = 25_000;
const PAGE: usize = 50;
const RESPONSE_LIMIT: usize = 2 * 1024 * 1024;
const SCOPE: &str = "include_likes=true&include_availability=true&include_releases=true";

pub(crate) trait SyncIo: AccountIo {
    fn sync_request(
        &self,
        method: &str,
        url: &Url,
        token: &str,
        idempotency: Option<Uuid>,
        body: Option<&Value>,
        limit: usize,
    ) -> Result<HttpReply>;
    fn project(&self, server: Uuid, account: Uuid, action: &str, args: Value) -> Result<Value>;
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct Stored {
    cursor: Option<String>,
    request_id: Option<Uuid>,
    snapshot_id: Option<Uuid>,
    snapshot_cursor: Option<String>,
    page_cursor: Option<String>,
    staged_count: u64,
    staged_bytes: u64,
    recording_count: u64,
    playlist_count: u64,
    like_count: u64,
    pending_count: u64,
    conflict_count: u64,
}

#[derive(Clone, Serialize)]
pub(crate) struct SyncView {
    state: &'static str,
    recordings: u64,
    playlists: u64,
    likes: u64,
    pending: u64,
    conflicts: u64,
    staged: u64,
}

impl SyncView {
    #[cfg(target_os = "android")]
    pub(crate) fn is_syncing(&self) -> bool {
        self.state == "syncing"
    }
}

impl Stored {
    fn view(&self, state: &'static str) -> SyncView {
        SyncView {
            state,
            recordings: self.recording_count,
            playlists: self.playlist_count,
            likes: self.like_count,
            pending: self.pending_count,
            conflicts: self.conflict_count,
            staged: self.staged_count,
        }
    }
}

#[derive(Deserialize)]
struct Snapshot {
    id: Uuid,
    snapshot_cursor: String,
}
#[derive(Deserialize)]
struct SnapshotPage {
    items: Vec<Change>,
    next_page_cursor: Option<String>,
    has_more: bool,
}
#[derive(Deserialize)]
struct PullPage {
    items: Vec<Change>,
    next_cursor: String,
    has_more: bool,
}
#[derive(Deserialize)]
struct ItemsPage {
    items: Vec<Item>,
    next_cursor: Option<String>,
}
#[derive(Deserialize)]
struct Item {
    id: Uuid,
    recording_id: Uuid,
    position: u64,
    #[serde(default)]
    added_at: Option<i64>,
}

impl<I: SyncIo> AccountCore<'_, I> {
    fn store(&self, s: &Session, action: &str, args: Value) -> Result<Stored> {
        serde_json::from_value(self.0.project(s.server, s.user.id, action, args)?)
            .map_err(|_| AccountError("SYNC_STORAGE_UNAVAILABLE"))
    }

    fn fetch<T: DeserializeOwned>(
        &self,
        file: &mut AccountFile,
        path: &str,
        method: &str,
        request_id: Option<Uuid>,
        body: Option<&Value>,
    ) -> Result<T> {
        let mut attempt = 0;
        loop {
            let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
            let target = session
                .origin
                .join(path)
                .map_err(|_| AccountError::INVALID_URL)?;
            let reply = self.0.sync_request(
                method,
                &target,
                &session.access,
                request_id,
                body,
                RESPONSE_LIMIT,
            )?;
            let payload = Zeroizing::new(reply.body);
            if (200..300).contains(&reply.status) {
                return serde_json::from_str(&payload).map_err(|_| AccountError::UNEXPECTED);
            }
            let error: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
            let error = if reply.status >= 500 {
                AccountError("SERVICE_UNAVAILABLE")
            } else {
                AccountError::from_code(error["code"].as_str().unwrap_or(""))
            };
            if error == AccountError::SIGNED_OUT && attempt == 0 {
                self.rotate(file)?;
                attempt += 1;
            } else {
                return Err(error);
            }
        }
    }

    pub(crate) fn sync_step(&self) -> Result<SyncView> {
        let (mut file, _) = self.load()?;
        let session = file.session.as_ref().ok_or(AccountError::SIGNED_OUT)?;
        if session.user.status != "active" {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        let stored = self.store(session, "state", json!({}))?;
        let result = match self.check_profile(&mut file) {
            Ok(()) => self.sync_online(&mut file, stored),
            Err(error)
                if error.permits_offline()
                    && file.session.as_ref().is_some_and(Session::can_read_offline) =>
            {
                return Ok(stored.view(if stored.cursor.is_some() {
                    "offline"
                } else {
                    "offline_empty"
                }));
            }
            Err(error) => Err(error),
        };
        match result {
            Err(error) if error.terminal() => {
                self.end_session(&mut file, error)?;
                Err(error)
            }
            other => other,
        }
    }

    fn sync_online(&self, file: &mut AccountFile, mut stored: Stored) -> Result<SyncView> {
        if file
            .session
            .as_ref()
            .ok_or(AccountError::SIGNED_OUT)?
            .user
            .status
            != "active"
        {
            return Err(AccountError("AUTH_FORBIDDEN"));
        }
        if stored.pending_count > 0 {
            self.replay(file)?;
            stored = self.store(file.session.as_ref().unwrap(), "state", json!({}))?;
        }
        // Resume an interrupted snapshot before incremental pull; never publish partial rows.
        if stored.request_id.is_none() && stored.cursor.is_some() {
            match self.pull_step(file, &stored) {
                Ok(view) => return Ok(view),
                Err(AccountError("CURSOR_EXPIRED" | "SYNC_CONFLICT" | "PLAYLIST_NOT_FOUND")) => {}
                Err(error) => return Err(error),
            }
        }
        if stored.request_id.is_none() {
            stored = self.store(
                file.session.as_ref().unwrap(),
                "begin",
                json!({"request_id":Uuid::new_v4()}),
            )?;
        }
        let request = stored.request_id.ok_or(AccountError::UNEXPECTED)?;
        if stored.snapshot_id.is_none() {
            let snapshot: Snapshot = self.fetch(
                file,
                &format!("v1/sync/snapshots?{SCOPE}"),
                "POST",
                Some(request),
                None,
            )?;
            if snapshot.id.is_nil() || !valid_cursor(&snapshot.snapshot_cursor) {
                return Err(AccountError::UNEXPECTED);
            }
            stored=self.store(file.session.as_ref().unwrap(),"opened",json!({
                "request_id":request,"snapshot_id":snapshot.id,"snapshot_cursor":snapshot.snapshot_cursor
            }))?;
        }
        let snapshot = stored.snapshot_id.ok_or(AccountError::UNEXPECTED)?;
        if stored
            .snapshot_cursor
            .as_deref()
            .is_none_or(|c| !valid_cursor(c))
        {
            return Err(AccountError::UNEXPECTED);
        }
        let path = with_cursor(
            &format!("v1/sync/snapshots/{snapshot}?limit={PAGE}"),
            stored.page_cursor.as_deref(),
        )?;
        let page: SnapshotPage = match self.fetch(file, &path, "GET", None, None) {
            Ok(page) => page,
            Err(AccountError("SNAPSHOT_NOT_FOUND" | "CURSOR_EXPIRED")) => {
                let next = self.store(file.session.as_ref().unwrap(), "discard", json!({}))?;
                return Ok(next.view("syncing"));
            }
            Err(error) => return Err(error),
        };
        if page.items.len() > PAGE
            || page.has_more != page.next_page_cursor.is_some()
            || page.next_page_cursor.as_ref().is_some_and(|c| {
                !valid_cursor(c) || Some(c) == stored.page_cursor.as_ref() || page.items.is_empty()
            })
        {
            return Err(AccountError::UNEXPECTED);
        }
        let mut bytes = 0u64;
        let mut rows = Vec::with_capacity(page.items.len());
        let mut seq = stored.staged_count;
        for change in page.items {
            seq += 1;
            if change.seq != seq || seq > MAX_ROWS {
                return Err(AccountError::UNEXPECTED);
            }
            let row = Row::from_change(change, true)?;
            bytes += row
                .payload
                .as_ref()
                .map(|p| p.to_string().len() as u64)
                .unwrap_or(0);
            rows.push(row);
        }
        if stored.staged_bytes + bytes > 16 * 1024 * 1024 {
            return Err(AccountError::UNEXPECTED);
        }
        let next=self.store(file.session.as_ref().unwrap(),"stage",json!({
            "snapshot_id":snapshot,"expected_page":stored.page_cursor,"expected_count":stored.staged_count,
            "next_page":page.next_page_cursor,"rows":rows,"bytes":bytes,
        }))?;
        // Even after final snapshot publication, pull changes since its watermark.
        Ok(next.view("syncing"))
    }

    fn pull_step(&self, file: &mut AccountFile, stored: &Stored) -> Result<SyncView> {
        let cursor = stored.cursor.as_deref().ok_or(AccountError::UNEXPECTED)?;
        let path = with_cursor(&format!("v1/sync/pull?limit={PAGE}&{SCOPE}"), Some(cursor))?;
        let page: PullPage = self.fetch(file, &path, "GET", None, None)?;
        if page.items.len() > PAGE
            || !valid_cursor(&page.next_cursor)
            || (page.has_more && (page.items.is_empty() || page.next_cursor == cursor))
        {
            return Err(AccountError::UNEXPECTED);
        }
        let mut seq = 0;
        let mut rows = Vec::new();
        for change in page.items {
            if change.seq <= seq {
                return Err(AccountError::UNEXPECTED);
            }
            seq = change.seq;
            rows.push(Row::from_change(change, false)?);
        }
        // Only the latest playlist revision in this page may be read.
        let mut seen = std::collections::HashSet::new();
        rows.reverse();
        rows.retain(|row| row.kind != "playlist" || seen.insert(row.key.clone()));
        rows.reverse();
        let expected: u64 = rows.iter().map(Row::count_positions).sum();
        if expected > MAX_ROWS {
            return Err(AccountError("SYNC_CONFLICT"));
        }
        let mut updates = Vec::new();
        for row in rows {
            let positions = self.positions(file, &row)?;
            updates.push(row);
            updates.extend(positions);
        }
        let next = self.store(
            file.session.as_ref().unwrap(),
            "pull",
            json!({"expected_cursor":cursor,
            "next_cursor":page.next_cursor,"rows":updates,"complete":!page.has_more}),
        )?;
        Ok(next.view(if page.has_more { "syncing" } else { "ready" }))
    }

    fn positions(&self, file: &mut AccountFile, row: &Row) -> Result<Vec<Row>> {
        let expected = row.count_positions();
        let mut rows = Vec::new();
        let mut seen = std::collections::HashSet::new();
        let mut cursor: Option<String> = None;
        let id = Uuid::parse_str(&row.key).unwrap_or_default();
        while (rows.len() as u64) < expected {
            if id.is_nil() {
                return Err(AccountError::UNEXPECTED);
            }
            let path = with_cursor(
                &format!(
                    "v1/me/playlists/{id}/items?version={}&limit=25",
                    row.version
                ),
                cursor.as_deref(),
            )?;
            let page: ItemsPage = self.fetch(file, &path, "GET", None, None)?;
            if page.items.is_empty()
                || page.items.len() > 25
                || rows.len() as u64 + page.items.len() as u64 > expected
            {
                return Err(AccountError::UNEXPECTED);
            }
            for item in page.items {
                if item.id.is_nil()
                    || !seen.insert(item.id)
                    || item.recording_id.is_nil()
                    || item.position != rows.len() as u64
                {
                    return Err(AccountError::UNEXPECTED);
                }
                rows.push(Row{kind:"playlist_item".into(),key:item.id.to_string(),version:row.version,
                    payload:Some(json!({"id":item.id,"recording_id":item.recording_id,"playlist_id":id,"position":item.position,"added_at":item.added_at})),playlist_id:Some(id)});
            }
            if ((rows.len() as u64) < expected) != page.next_cursor.is_some()
                || page
                    .next_cursor
                    .as_ref()
                    .is_some_and(|c| !valid_cursor(c) || Some(c) == cursor.as_ref())
            {
                return Err(AccountError::UNEXPECTED);
            }
            cursor = page.next_cursor;
        }
        Ok(rows)
    }
}

fn with_cursor(path: &str, cursor: Option<&str>) -> Result<String> {
    if let Some(cursor) = cursor {
        if !valid_cursor(cursor) {
            return Err(AccountError::UNEXPECTED);
        }
        Ok(format!("{path}&cursor={cursor}"))
    } else {
        Ok(path.into())
    }
}

#[cfg(test)]
mod tests;

use axum::{
    extract::{rejection::PathRejection, Path},
    http::StatusCode,
};
use sqlx::QueryBuilder;
use uuid::Uuid;

use super::*;
use crate::{
    auth::{idempotency_key, iso_time, now_ms},
    catalog::{RecordingRow, Track, SELECT_TRACK},
    playlists::{snapshot_likes, Playlist, SELECT_PLAYLIST},
};

const LIFETIME_MS: i64 = 5 * 60 * 1000;
const MAX_ACTIVE: i64 = 4;
const MAX_PER_ACCOUNT: i64 = 2;
const MAX_ROWS: usize = 25_000;
const MAX_PAYLOAD_BYTES: usize = 16 * 1024 * 1024;
const INSERT_BATCH: usize = 100;

#[derive(sqlx::FromRow)]
struct Snapshot {
    id: String,
    epoch: String,
    watermark: i64,
    pull_cursor: String,
    expires_at: i64,
    include_likes: bool,
    include_availability: bool,
    include_releases: bool,
}

impl Snapshot {
    fn response(self) -> Result<Response, AuthFailure> {
        Ok((
            StatusCode::CREATED,
            [(header::CACHE_CONTROL, "no-store")],
            Json(serde_json::json!({
                "id": self.id,
                "snapshot_cursor": self.pull_cursor,
                "expires_at": iso_time(self.expires_at)?,
            })),
        )
            .into_response())
    }

    fn is_current(&self, now: i64, epoch: &str, retained_through: i64, head: i64) -> bool {
        self.expires_at > now
            && self.epoch == epoch
            && (retained_through..=head).contains(&self.watermark)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SnapshotQuery {
    #[serde(default)]
    include_likes: bool,
    #[serde(default)]
    include_availability: bool,
    #[serde(default)]
    include_releases: bool,
}

pub(super) async fn create(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    query: Result<Query<SnapshotQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let mut transaction = sync.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let (epoch, retained_through, head) = watermark(&mut transaction).await?;
    sqlx::query("DELETE FROM sync_snapshots WHERE expires_at <= ?1 OR epoch != ?2 OR watermark < ?3 OR watermark > ?4")
        .bind(now).bind(&epoch).bind(retained_through).bind(head)
        .execute(&mut *transaction).await?;
    let existing: Option<Snapshot> = sqlx::query_as(
        "SELECT id, epoch, watermark, pull_cursor, expires_at, include_likes, include_availability, include_releases FROM sync_snapshots
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some(snapshot) = existing {
        if snapshot.include_likes != query.include_likes
            || snapshot.include_availability != query.include_availability
            || snapshot.include_releases != query.include_releases
        {
            return Err(AuthFailure::Conflict);
        }
        transaction.commit().await?;
        return snapshot.response();
    }
    let (total, owned, next_expiry, next_owned_expiry): (i64, i64, Option<i64>, Option<i64>) =
        sqlx::query_as(
            "SELECT count(*), coalesce(sum(user_id = ?1), 0), min(expires_at),
                min(CASE WHEN user_id = ?1 THEN expires_at END)
         FROM sync_snapshots",
        )
        .bind(&account.user_id)
        .fetch_one(&mut *transaction)
        .await?;
    if total >= MAX_ACTIVE || owned >= MAX_PER_ACCOUNT {
        let expiry = if owned >= MAX_PER_ACCOUNT {
            next_owned_expiry
        } else {
            next_expiry
        };
        let delay = expiry.map_or(1, |expiry| ((expiry - now + 999) / 1000).max(1));
        return Err(AuthFailure::RateLimited(delay as u64));
    }

    let rows = collect(&mut transaction, &account.user_id, &query).await?;
    let snapshot = Snapshot {
        id: Uuid::new_v4().to_string(),
        pull_cursor: sync.encode(
            Cursor {
                epoch: epoch.clone(),
                after: head,
            },
            release_context(
                pull_context(
                    &account.user_id,
                    query.include_likes,
                    query.include_availability,
                ),
                query.include_releases,
            )
            .as_bytes(),
        )?,
        epoch,
        watermark: head,
        expires_at: now_ms().ok_or(AuthFailure::Unavailable)? + LIFETIME_MS,
        include_likes: query.include_likes,
        include_availability: query.include_availability,
        include_releases: query.include_releases,
    };
    sqlx::query(
        "INSERT INTO sync_snapshots (id, user_id, device_id, request_id, epoch, watermark, pull_cursor, expires_at, include_likes, include_availability, include_releases)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(&snapshot.id).bind(&account.user_id).bind(&account.device_id).bind(request_id)
    .bind(&snapshot.epoch).bind(snapshot.watermark).bind(&snapshot.pull_cursor).bind(snapshot.expires_at)
    .bind(snapshot.include_likes)
    .bind(snapshot.include_availability)
    .bind(snapshot.include_releases)
    .execute(&mut *transaction).await?;
    for (batch, rows) in rows.chunks(INSERT_BATCH).enumerate() {
        let mut insert = QueryBuilder::new(
            "INSERT INTO sync_snapshot_entries (snapshot_id, seq, scope, kind, entity_id, version, payload) ",
        );
        insert.push_values(rows.iter().enumerate(), |mut values, (index, row)| {
            values
                .push_bind(&snapshot.id)
                .push_bind((batch * INSERT_BATCH + index + 1) as i64)
                .push_bind(row.scope)
                .push_bind(row.kind)
                .push_bind(&row.id)
                .push_bind(row.version)
                .push_bind(&row.payload);
        });
        insert.build().execute(&mut *transaction).await?;
    }
    transaction.commit().await?;
    snapshot.response()
}

#[derive(Serialize)]
struct SnapshotPage {
    items: Vec<Change>,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_page_cursor: Option<String>,
    has_more: bool,
}

pub(super) async fn page(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(sync): State<Arc<SyncState>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    query: Result<Query<PageQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit()?;
    let mut transaction = sync.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let snapshot: Snapshot = sqlx::query_as(
        "SELECT id, epoch, watermark, pull_cursor, expires_at, include_likes, include_availability, include_releases
         FROM sync_snapshots WHERE id = ? AND user_id = ?",
    )
    .bind(id.to_string())
    .bind(&account.user_id)
    .fetch_optional(&mut *transaction)
    .await?
    .ok_or(AuthFailure::SnapshotNotFound)?;
    let (epoch, retained_through, head) = watermark(&mut transaction).await?;
    if !snapshot.is_current(
        now_ms().ok_or(AuthFailure::Unavailable)?,
        &epoch,
        retained_through,
        head,
    ) {
        return Err(AuthFailure::CursorExpired);
    }
    let context = format!("snapshot/{}/{id}", account.user_id);
    let after: i64 = if let Some(cursor) = query.cursor {
        sync.decode(&cursor, context.as_bytes())?
    } else {
        0
    };
    let mut items: Vec<Change> = sqlx::query_as(
        "SELECT seq, scope, kind, entity_id, version, 'upsert' AS action, payload
         FROM sync_snapshot_entries WHERE snapshot_id = ? AND seq > ? ORDER BY seq LIMIT ?",
    )
    .bind(&snapshot.id)
    .bind(after)
    .bind(i64::from(limit) + 1)
    .fetch_all(&mut *transaction)
    .await?;
    transaction.commit().await?;

    let has_more = items.len() > usize::from(limit);
    items.truncate(usize::from(limit));
    let next_page_cursor = if has_more {
        let after = items.last().ok_or(AuthFailure::Unavailable)?.seq;
        Some(sync.encode(after, context.as_bytes())?)
    } else {
        None
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(SnapshotPage {
            items,
            next_page_cursor,
            has_more,
        }),
    )
        .into_response())
}

struct Entry {
    scope: &'static str,
    kind: &'static str,
    id: String,
    version: i64,
    payload: String,
}

async fn collect(
    database: &mut SqliteConnection,
    user: &str,
    query: &SnapshotQuery,
) -> Result<Vec<Entry>, AuthFailure> {
    #[derive(sqlx::FromRow)]
    struct VersionedTrack {
        revision: i64,
        #[sqlx(flatten)]
        track: RecordingRow,
    }

    let mut rows = Vec::new();
    let mut bytes = 0;
    let mut append = |scope, kind, id, version, payload: String| {
        bytes += payload.len();
        if rows.len() == MAX_ROWS || bytes > MAX_PAYLOAD_BYTES {
            return Err(AuthFailure::SnapshotTooLarge);
        }
        rows.push(Entry {
            scope,
            kind,
            id,
            version,
            payload,
        });
        Ok(())
    };
    let limit = (MAX_ROWS + 1) as i64;
    let mut select = QueryBuilder::new(SELECT_TRACK);
    select
        .push(" WHERE r.merged_to IS NULL ORDER BY r.id LIMIT ")
        .push_bind(limit);
    for row in select
        .build_query_as::<VersionedTrack>()
        .fetch_all(&mut *database)
        .await?
    {
        let id = row.track.id.clone();
        append(
            "catalog",
            "recording",
            id,
            row.revision,
            payload(&Track::try_from(row.track)?)?,
        )?;
    }
    for (id, version, target) in sqlx::query_as::<_, (String, i64, String)>(
        "SELECT id, revision, merged_to FROM recordings WHERE merged_to IS NOT NULL ORDER BY id LIMIT ?",
    ).bind(limit).fetch_all(&mut *database).await? {
        append("catalog", "recording_redirect", id, version, payload(&serde_json::json!({"recording_id":target}))?)?;
    }
    if query.include_releases {
        for album in crate::collection::snapshot_albums(database, user, limit).await? {
            append(
                "personal",
                "save_album",
                album.entity_id.clone(),
                album.version,
                payload(&album)?,
            )?;
        }
        for artist in crate::collection::snapshot_artists(database, user, limit).await? {
            append(
                "personal",
                "follow_artist",
                artist.entity_id.clone(),
                artist.version,
                payload(&artist)?,
            )?;
        }
        let releases: Vec<(String, i64)> =
            sqlx::query_as("SELECT id,revision FROM releases ORDER BY id LIMIT ?")
                .bind(limit)
                .fetch_all(&mut *database)
                .await?;
        for (id, version) in releases {
            let body = crate::catalog::release_sync::payload(database, &id).await?;
            append("catalog", "release", id, version, body)?;
        }
    }
    let mut select = QueryBuilder::new(SELECT_PLAYLIST);
    select
        .push_bind(user)
        .push(" ORDER BY p.id LIMIT ")
        .push_bind(limit);
    for playlist in select
        .build_query_as::<Playlist>()
        .fetch_all(&mut *database)
        .await?
    {
        append(
            "personal",
            "playlist",
            playlist.id.clone(),
            playlist.revision,
            payload(&playlist)?,
        )?;
    }
    for (id, version, item) in sqlx::query_as::<_, (String, i64, String)>(
        "SELECT i.id, p.revision, json_object('id', i.id, 'playlist_id', p.id, 'recording_id', i.recording_id,
                     'position', row_number() OVER (PARTITION BY p.id ORDER BY i.order_key) - 1,
                     'added_order', a.added_order, 'added_at', a.added_at)
         FROM playlists p JOIN playlist_items i ON i.playlist_id = p.id AND i.user_id = p.user_id
         JOIN playlist_item_additions a ON a.item_id = i.id
         WHERE p.user_id = ? AND p.deleted_at IS NULL AND i.deleted_at IS NULL
         ORDER BY p.id, i.order_key LIMIT ?",
    ).bind(user).bind(limit).fetch_all(&mut *database).await? {
        append("personal", "playlist_item", id, version, item)?;
    }
    if query.include_likes {
        for like in snapshot_likes(database, user, limit).await? {
            append(
                "personal",
                "like",
                like.entity_id.clone(),
                like.version,
                payload(&like)?,
            )?;
        }
    }
    if query.include_availability {
        for (version, report) in availability::snapshot_rows(database, user, limit).await? {
            append(
                "personal",
                "availability",
                report.recording_id.clone(),
                version,
                payload(&report)?,
            )?;
        }
    }
    Ok(rows)
}

fn payload(value: &impl Serialize) -> Result<String, AuthFailure> {
    serde_json::to_string(value).map_err(|_| AuthFailure::Unavailable)
}

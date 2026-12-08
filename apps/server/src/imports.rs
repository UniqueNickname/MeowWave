use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::Arc,
};

use axum::{
    extract::{
        rejection::{JsonRejection, PathRejection},
        ConnectInfo, DefaultBodyLimit, Path, State,
    },
    http::{header, HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Json, Router,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::{SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::{
    auth::{idempotency_key, iso_time, local_peer, now_ms, require_active, AuthFailure},
    catalog::{resolve_track, Track},
    playlists::{apply_create, get_playlist, Playlist, PlaylistInput},
};

mod matching;
use matching::{fingerprint, match_item, ItemState, MatchOutcome};

/// Снимок сопоставления остаётся подтверждаемым неделю.
const PREVIEW_TTL_MS: i64 = 7 * 24 * 60 * 60 * 1000;
const MAX_ITEMS: usize = 1_000;
const ORDER_GAP: i64 = 1_024;

struct Imports {
    database: SqlitePool,
}

pub(crate) fn router(database: SqlitePool) -> Router {
    Router::new()
        .route("/v1/me/imports/preview", post(create_preview))
        .route("/v1/me/imports/preview/{preview_id}", get(read_preview))
        .route("/v1/me/imports/preview/{preview_id}/confirm", post(confirm))
        .layer(DefaultBodyLimit::max(512 * 1024))
        .with_state(Arc::new(Imports { database }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ImportSource {
    Spotify,
    Yandex,
    Json,
    Csv,
    Txt,
    M3u,
    M3u8,
    LocalFiles,
    Manual,
}

impl ImportSource {
    const NAMES: [(&'static str, Self); 9] = [
        ("spotify", Self::Spotify),
        ("yandex", Self::Yandex),
        ("json", Self::Json),
        ("csv", Self::Csv),
        ("txt", Self::Txt),
        ("m3u", Self::M3u),
        ("m3u8", Self::M3u8),
        ("local_files", Self::LocalFiles),
        ("manual", Self::Manual),
    ];

    fn parse(value: &str) -> Option<Self> {
        Self::NAMES
            .into_iter()
            .find_map(|(name, source)| (name == value).then_some(source))
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Spotify => "spotify",
            Self::Yandex => "yandex",
            Self::Json => "json",
            Self::Csv => "csv",
            Self::Txt => "txt",
            Self::M3u => "m3u",
            Self::M3u8 => "m3u8",
            Self::LocalFiles => "local_files",
            Self::Manual => "manual",
        }
    }
}

impl Serialize for ImportSource {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// Строка снимка, разобранного и нормализованного на клиенте: сервер не читает файлы.
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ImportItem {
    line_id: String,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    artists: Vec<String>,
    #[serde(default)]
    duration_ms: Option<i64>,
    #[serde(default)]
    provider_ref: Option<String>,
    #[serde(default)]
    recording_id: Option<Uuid>,
}

impl ImportItem {
    fn is_valid(&self) -> bool {
        valid_label(&self.line_id, 128)
            && self
                .title
                .as_deref()
                .is_none_or(|title| valid_label(title, 300))
            && self.artists.len() <= 20
            && self.artists.iter().all(|artist| valid_label(artist, 128))
            && self
                .provider_ref
                .as_deref()
                .is_none_or(|reference| valid_label(reference, 512))
            && self
                .duration_ms
                .is_none_or(|duration| duration > 0 && duration <= 86_400_000)
            && (self.title.is_some() || self.recording_id.is_some() || self.provider_ref.is_some())
    }
}

fn valid_label(value: &str, max_chars: usize) -> bool {
    !value.trim().is_empty()
        && value.chars().count() <= max_chars
        && !value.chars().any(char::is_control)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PreviewInput {
    source: String,
    items: Vec<ImportItem>,
}

#[derive(Serialize)]
struct Preview {
    id: String,
    source: String,
    checksum: String,
    state: String,
    counts: Counts,
    created_at: String,
    expires_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    applied_at: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    playlist_id: Option<String>,
    items: Vec<PreviewItem>,
}

#[derive(Serialize)]
struct PreviewItem {
    position: i64,
    line_id: String,
    state: ItemState,
    payload: Value,
    #[serde(skip_serializing_if = "Option::is_none")]
    recording: Option<Track>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    candidates: Vec<Track>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duplicate_of: Option<i64>,
    already_imported: bool,
}

#[derive(Default, Deserialize, Serialize)]
struct Counts {
    exact: usize,
    probable: usize,
    unmatched: usize,
    duplicate: usize,
    unavailable: usize,
    already_imported: usize,
}

impl Counts {
    fn add(&mut self, outcome: &MatchOutcome) {
        if outcome.already_imported {
            self.already_imported += 1;
        }
        match outcome.state {
            ItemState::Exact => self.exact += 1,
            ItemState::Probable => self.probable += 1,
            ItemState::Unmatched => self.unmatched += 1,
            ItemState::Duplicate => self.duplicate += 1,
            ItemState::Unavailable => self.unavailable += 1,
        }
    }
}

#[derive(Serialize)]
struct PreviouslyApplied {
    preview_id: String,
    playlist_id: String,
    applied_at: String,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct ConfirmInput {
    playlist: PlaylistInput,
    #[serde(default)]
    resolutions: Vec<Resolution>,
    #[serde(default)]
    skip: Vec<String>,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Resolution {
    line_id: String,
    recording_id: Uuid,
}

#[derive(Serialize)]
struct ConfirmResult {
    preview_id: String,
    playlist: Playlist,
    counts: Counts,
    imported: Vec<ImportedLine>,
    skipped: Vec<String>,
    unresolved: Vec<String>,
}

#[derive(Serialize)]
struct ImportedLine {
    line_id: String,
    recording_id: String,
    position: i64,
}

#[derive(sqlx::FromRow)]
struct PreviewRow {
    id: String,
    source: String,
    checksum: String,
    state: String,
    counts: String,
    created_at: i64,
    expires_at: i64,
    applied_at: Option<i64>,
    playlist_id: Option<String>,
}

#[derive(sqlx::FromRow)]
struct ItemRow {
    position: i64,
    line_id: String,
    state: String,
    payload: String,
    recording_id: Option<String>,
    provider_ref: Option<String>,
    already_imported: bool,
    duplicate_of: Option<i64>,
    candidates: String,
}

async fn create_preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(imports): State<Arc<Imports>>,
    headers: HeaderMap,
    input: Result<Json<PreviewInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    let source = ImportSource::parse(&input.source).ok_or(AuthFailure::Validation)?;
    if input.items.is_empty()
        || input.items.len() > MAX_ITEMS
        || !input.items.iter().all(ImportItem::is_valid)
    {
        return Err(AuthFailure::Validation);
    }
    let mut line_ids = BTreeSet::new();
    if !input
        .items
        .iter()
        .all(|item| line_ids.insert(&item.line_id))
    {
        return Err(AuthFailure::Validation);
    }
    let checksum = hex_digest(
        &serde_json::to_vec(&StoredSnapshot {
            source: source.as_str(),
            items: &input.items,
        })
        .map_err(|_| AuthFailure::Unavailable)?,
    );

    let mut transaction = imports.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let preview_id = Uuid::new_v4().to_string();
    let expires_at = now
        .checked_add(PREVIEW_TTL_MS)
        .ok_or(AuthFailure::Unavailable)?;

    let mut planned_rows = Vec::with_capacity(input.items.len());
    let mut counts = Counts::default();
    let mut first_position: BTreeMap<String, i64> = BTreeMap::new();
    for (position, item) in (0_i64..).zip(&input.items) {
        let outcome = analyze(
            &mut transaction,
            &account.user_id,
            source,
            position,
            item,
            &mut first_position,
        )
        .await?;
        counts.add(&outcome);
        planned_rows.push((position, item, outcome));
    }

    let counts_json = serde_json::to_string(&counts).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO import_previews
         (id, user_id, source, checksum, state, counts, created_at, expires_at)
         VALUES (?, ?, ?, ?, 'open', ?, ?, ?)",
    )
    .bind(&preview_id)
    .bind(&account.user_id)
    .bind(source.as_str())
    .bind(&checksum)
    .bind(&counts_json)
    .bind(now)
    .bind(expires_at)
    .execute(&mut *transaction)
    .await?;
    for (position, item, outcome) in planned_rows {
        let payload = serde_json::to_value(item).map_err(|_| AuthFailure::Unavailable)?;
        let candidates =
            serde_json::to_value(&outcome.candidates).map_err(|_| AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO import_preview_items
             (preview_id, position, line_id, payload, state, recording_id, provider_ref,
              already_imported, duplicate_of, candidates)
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        )
        .bind(&preview_id)
        .bind(position)
        .bind(&item.line_id)
        .bind(payload.to_string())
        .bind(outcome.state.as_str())
        .bind(&outcome.recording_id)
        .bind(&item.provider_ref)
        .bind(i64::from(outcome.already_imported))
        .bind(outcome.duplicate_of)
        .bind(candidates.to_string())
        .execute(&mut *transaction)
        .await?;
    }
    let previously_applied = applied_snapshot(
        &mut transaction,
        &account.user_id,
        source.as_str(),
        &checksum,
        &preview_id,
    )
    .await?;
    let preview = render_preview(&mut transaction, &preview_id).await?;
    transaction.commit().await?;
    Ok(response(
        StatusCode::CREATED,
        json!({ "preview": preview, "previously_applied": previously_applied }),
    ))
}

/// Нормализованное содержимое снимка для контрольной суммы повторного импорта.
#[derive(Serialize)]
struct StoredSnapshot<'a> {
    source: &'static str,
    items: &'a [ImportItem],
}

async fn analyze(
    database: &mut SqliteConnection,
    user_id: &str,
    source: ImportSource,
    position: i64,
    item: &ImportItem,
    first_position: &mut BTreeMap<String, i64>,
) -> Result<MatchOutcome, AuthFailure> {
    let key = fingerprint(source.as_str(), item);
    if let Some(previous) = key
        .as_ref()
        .and_then(|key| first_position.get(key).copied())
    {
        return Ok(MatchOutcome {
            state: ItemState::Duplicate,
            duplicate_of: Some(previous),
            ..MatchOutcome::default()
        });
    }
    let outcome = linked_or_matched(database, user_id, source, item).await?;
    if let Some(key) = key {
        first_position.insert(key, position);
    }
    Ok(outcome)
}

async fn linked_or_matched(
    database: &mut SqliteConnection,
    user_id: &str,
    source: ImportSource,
    item: &ImportItem,
) -> Result<MatchOutcome, AuthFailure> {
    if let Some(reference) = item.provider_ref.as_deref() {
        let linked: Option<String> = sqlx::query_scalar(
            "SELECT recording_id FROM import_links
             WHERE user_id = ? AND source = ? AND provider_ref = ?",
        )
        .bind(user_id)
        .bind(source.as_str())
        .bind(reference)
        .fetch_optional(&mut *database)
        .await?;
        if let Some(recording_id) = linked {
            if let Some(track) = resolve_track(database, &recording_id).await? {
                return Ok(MatchOutcome {
                    state: ItemState::Exact,
                    recording_id: Some(track.id.to_string()),
                    already_imported: true,
                    ..MatchOutcome::default()
                });
            }
        }
    }
    match_item(database, item).await
}

async fn applied_snapshot(
    database: &mut SqliteConnection,
    user_id: &str,
    source: &str,
    checksum: &str,
    current: &str,
) -> Result<Option<PreviouslyApplied>, AuthFailure> {
    let applied: Option<(String, Option<String>, Option<i64>)> = sqlx::query_as(
        "SELECT id, playlist_id, applied_at FROM import_previews
         WHERE user_id = ? AND source = ? AND checksum = ? AND state = 'applied' AND id <> ?
         ORDER BY applied_at DESC LIMIT 1",
    )
    .bind(user_id)
    .bind(source)
    .bind(checksum)
    .bind(current)
    .fetch_optional(database)
    .await?;
    let Some((preview_id, Some(playlist_id), Some(applied_at))) = applied else {
        return Ok(None);
    };
    Ok(Some(PreviouslyApplied {
        preview_id,
        playlist_id,
        applied_at: iso_time(applied_at)?,
    }))
}

async fn preview_row(
    database: &mut SqliteConnection,
    user_id: &str,
    preview_id: &str,
) -> Result<Option<PreviewRow>, AuthFailure> {
    Ok(sqlx::query_as::<_, PreviewRow>(
        "SELECT id, source, checksum, state, counts, created_at, expires_at, applied_at, playlist_id
         FROM import_previews WHERE user_id = ? AND id = ?",
    )
    .bind(user_id)
    .bind(preview_id)
    .fetch_optional(database)
    .await?)
}

async fn render_preview(
    database: &mut SqliteConnection,
    preview_id: &str,
) -> Result<Preview, AuthFailure> {
    let row: PreviewRow = sqlx::query_as(
        "SELECT id, source, checksum, state, counts, created_at, expires_at, applied_at, playlist_id
         FROM import_previews WHERE id = ?",
    )
    .bind(preview_id)
    .fetch_one(&mut *database)
    .await?;
    let items = sqlx::query_as::<_, ItemRow>(
        "SELECT position, line_id, state, payload, recording_id, provider_ref, already_imported,
                duplicate_of, candidates
         FROM import_preview_items WHERE preview_id = ? ORDER BY position",
    )
    .bind(preview_id)
    .fetch_all(&mut *database)
    .await?;
    let counts = serde_json::from_str(&row.counts).map_err(|_| AuthFailure::Unavailable)?;
    let mut preview_items = Vec::with_capacity(items.len());
    for item in items {
        let payload = serde_json::from_str(&item.payload).map_err(|_| AuthFailure::Unavailable)?;
        let recording = match &item.recording_id {
            Some(recording_id) => resolve_track(database, recording_id).await?,
            None => None,
        };
        let ids: Vec<String> =
            serde_json::from_str(&item.candidates).map_err(|_| AuthFailure::Unavailable)?;
        let mut candidates = Vec::with_capacity(ids.len());
        for id in ids {
            if let Some(track) = resolve_track(database, &id).await? {
                candidates.push(track);
            }
        }
        preview_items.push(PreviewItem {
            position: item.position,
            line_id: item.line_id,
            state: ItemState::parse(&item.state).ok_or(AuthFailure::Unavailable)?,
            payload,
            recording,
            candidates,
            duplicate_of: item.duplicate_of,
            already_imported: item.already_imported,
        });
    }
    Ok(Preview {
        id: row.id,
        source: row.source,
        checksum: row.checksum,
        state: row.state,
        counts,
        created_at: iso_time(row.created_at)?,
        expires_at: iso_time(row.expires_at)?,
        applied_at: row.applied_at.map(iso_time).transpose()?,
        playlist_id: row.playlist_id,
        items: preview_items,
    })
}

async fn read_preview(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(imports): State<Arc<Imports>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let preview_id = id.to_string();
    let mut transaction = imports.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let row = preview_row(&mut transaction, &account.user_id, &preview_id)
        .await?
        .ok_or(AuthFailure::ImportPreviewNotFound)?;
    if row.state == "open" && row.expires_at <= now_ms().ok_or(AuthFailure::Unavailable)? {
        expire(&mut transaction, &preview_id).await?;
    }
    let preview = render_preview(&mut transaction, &preview_id).await?;
    transaction.commit().await?;
    Ok(response(StatusCode::OK, preview))
}

async fn expire(database: &mut SqliteConnection, preview_id: &str) -> Result<(), AuthFailure> {
    sqlx::query("UPDATE import_previews SET state = 'expired' WHERE id = ? AND state = 'open'")
        .bind(preview_id)
        .execute(database)
        .await?;
    Ok(())
}

async fn confirm(
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(imports): State<Arc<Imports>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
    input: Result<Json<ConfirmInput>, JsonRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(peer)?;
    let Path(id) = path.map_err(|_| AuthFailure::Validation)?;
    let request_id = idempotency_key(&headers)
        .ok_or(AuthFailure::Validation)?
        .to_string();
    let Json(input) = input.map_err(|_| AuthFailure::Validation)?;
    input.playlist.validate()?;
    if input.resolutions.len() > MAX_ITEMS || input.skip.len() > MAX_ITEMS {
        return Err(AuthFailure::Validation);
    }
    let digest = Sha256::digest(serde_json::to_vec(&input).map_err(|_| AuthFailure::Unavailable)?);
    let preview_id = id.to_string();

    let mut transaction = imports.database.begin_with("BEGIN IMMEDIATE").await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let receipt: Option<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT digest, response FROM import_receipts
         WHERE user_id = ? AND device_id = ? AND request_id = ?",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .fetch_optional(&mut *transaction)
    .await?;
    if let Some((saved, body)) = receipt {
        if saved != digest.as_slice() {
            return Err(AuthFailure::Conflict);
        }
        let result: Value = serde_json::from_str(&body).map_err(|_| AuthFailure::Unavailable)?;
        transaction.commit().await?;
        return Ok(response(StatusCode::CREATED, result));
    }

    let row = preview_row(&mut transaction, &account.user_id, &preview_id)
        .await?
        .ok_or(AuthFailure::ImportPreviewNotFound)?;
    if row.state == "applied" {
        return Err(AuthFailure::ImportAlreadyApplied);
    }
    if row.state == "expired" || row.expires_at <= now_ms().ok_or(AuthFailure::Unavailable)? {
        expire(&mut transaction, &preview_id).await?;
        return Err(AuthFailure::ImportPreviewExpired);
    }
    if applied_snapshot(
        &mut transaction,
        &account.user_id,
        &row.source,
        &row.checksum,
        &preview_id,
    )
    .await?
    .is_some()
    {
        return Err(AuthFailure::ImportAlreadyApplied);
    }

    let items = sqlx::query_as::<_, ItemRow>(
        "SELECT position, line_id, state, payload, recording_id, provider_ref, already_imported,
                duplicate_of, candidates
         FROM import_preview_items WHERE preview_id = ? ORDER BY position",
    )
    .bind(&preview_id)
    .fetch_all(&mut *transaction)
    .await?;
    let skip: BTreeSet<&str> = input.skip.iter().map(String::as_str).collect();
    if !input.skip.iter().all(|line_id| {
        items
            .iter()
            .any(|item| &item.line_id == line_id && item.state != "duplicate")
    }) {
        return Err(AuthFailure::Validation);
    }
    let mut chosen: BTreeMap<&str, Uuid> = BTreeMap::new();
    for resolution in &input.resolutions {
        let known = items
            .iter()
            .any(|item| item.line_id == resolution.line_id && item.state != "duplicate");
        if !known
            || chosen
                .insert(resolution.line_id.as_str(), resolution.recording_id)
                .is_some()
        {
            return Err(AuthFailure::Validation);
        }
    }
    let counts: Counts = serde_json::from_str(&row.counts).map_err(|_| AuthFailure::Unavailable)?;
    let mut planned: Vec<(String, String, Option<String>)> = Vec::new();
    let mut skipped = Vec::new();
    let mut unresolved = Vec::new();
    for item in items {
        if item.state == "duplicate" {
            continue;
        }
        if skip.contains(item.line_id.as_str()) {
            skipped.push(item.line_id);
            continue;
        }
        let selected = match chosen.get(item.line_id.as_str()).copied() {
            Some(recording_id) => recording_id.to_string(),
            None => match item.recording_id {
                Some(recording_id) => recording_id,
                None => {
                    unresolved.push(item.line_id);
                    continue;
                }
            },
        };
        let Some(track) = resolve_track(&mut transaction, &selected).await? else {
            return Err(AuthFailure::TrackNotFound);
        };
        planned.push((item.line_id, track.id.to_string(), item.provider_ref));
    }

    let (mut playlist, _) = apply_create(&mut transaction, &account, &request_id, input.playlist)
        .await
        .map_err(|error| match error {
            AuthFailure::SyncConflict => AuthFailure::Conflict,
            error => error,
        })?;
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let mut imported = Vec::with_capacity(planned.len());
    for (index, (line_id, recording_id, provider_ref)) in planned.iter().enumerate() {
        let position = i64::try_from(index).map_err(|_| AuthFailure::Unavailable)?;
        let order_key = ORDER_GAP
            .checked_mul(position.checked_add(1).ok_or(AuthFailure::Unavailable)?)
            .ok_or(AuthFailure::Unavailable)?;
        sqlx::query(
            "INSERT INTO playlist_items (id, user_id, playlist_id, recording_id, order_key)
             VALUES (?, ?, ?, ?, ?)",
        )
        .bind(Uuid::new_v4().to_string())
        .bind(&account.user_id)
        .bind(&playlist.id)
        .bind(recording_id)
        .bind(order_key)
        .execute(&mut *transaction)
        .await?;
        if let Some(reference) = provider_ref.as_deref() {
            link(
                &mut transaction,
                &account.user_id,
                &row.source,
                reference,
                recording_id,
                &preview_id,
                now,
            )
            .await?;
        }
        imported.push(ImportedLine {
            line_id: line_id.clone(),
            recording_id: recording_id.clone(),
            position,
        });
    }

    if !planned.is_empty() {
        sqlx::query("UPDATE playlists SET revision = revision + 1 WHERE user_id = ? AND id = ?")
            .bind(&account.user_id)
            .bind(&playlist.id)
            .execute(&mut *transaction)
            .await?;
        playlist = get_playlist(&mut transaction, &account.user_id, &playlist.id)
            .await?
            .ok_or(AuthFailure::Unavailable)?;
        publish(&mut transaction, &account.user_id, &playlist).await?;
    }

    let result = ConfirmResult {
        preview_id: preview_id.clone(),
        playlist,
        counts,
        imported,
        skipped,
        unresolved,
    };
    let body = serde_json::to_string(&result).map_err(|_| AuthFailure::Unavailable)?;
    let updated = sqlx::query(
        "UPDATE import_previews SET state = 'applied', applied_at = ?, playlist_id = ?, result = ?
         WHERE id = ? AND state = 'open'",
    )
    .bind(now)
    .bind(&result.playlist.id)
    .bind(&body)
    .bind(&preview_id)
    .execute(&mut *transaction)
    .await?;
    if updated.rows_affected() != 1 {
        return Err(AuthFailure::ImportPreviewExpired);
    }
    sqlx::query(
        "INSERT INTO import_receipts (user_id, device_id, request_id, preview_id, digest, response)
         VALUES (?, ?, ?, ?, ?, ?)",
    )
    .bind(&account.user_id)
    .bind(&account.device_id)
    .bind(&request_id)
    .bind(&preview_id)
    .bind(digest.as_slice())
    .bind(&body)
    .execute(&mut *transaction)
    .await?;
    transaction.commit().await?;
    Ok(response(StatusCode::CREATED, result))
}

async fn link(
    database: &mut SqliteConnection,
    user_id: &str,
    source: &str,
    provider_ref: &str,
    recording_id: &str,
    preview_id: &str,
    now: i64,
) -> Result<(), AuthFailure> {
    sqlx::query(
        "INSERT INTO import_links
         (user_id, source, provider_ref, recording_id, first_preview_id, last_preview_id,
          first_seen_at, last_seen_at)
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)
         ON CONFLICT (user_id, source, provider_ref) DO UPDATE SET
             recording_id = excluded.recording_id,
             last_preview_id = excluded.last_preview_id,
             last_seen_at = excluded.last_seen_at",
    )
    .bind(user_id)
    .bind(source)
    .bind(provider_ref)
    .bind(recording_id)
    .bind(preview_id)
    .bind(preview_id)
    .bind(now)
    .bind(now)
    .execute(database)
    .await?;
    Ok(())
}

async fn publish(
    database: &mut SqliteConnection,
    owner: &str,
    playlist: &Playlist,
) -> Result<(), AuthFailure> {
    let now = now_ms().ok_or(AuthFailure::Unavailable)?;
    let body = serde_json::to_string(playlist).map_err(|_| AuthFailure::Unavailable)?;
    sqlx::query(
        "INSERT INTO change_log (audience_id, scope, kind, entity_key, version, payload, operation, created_at)
         VALUES (?, 'personal', 'playlist', ?, ?, ?, 'upsert', ?)",
    )
    .bind(owner)
    .bind(&playlist.id)
    .bind(playlist.revision)
    .bind(body)
    .bind(now)
    .execute(database)
    .await?;
    Ok(())
}

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

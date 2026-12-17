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
    catalog::{self, resolve_track, Track},
    playlists::{apply_create, get_playlist, Playlist, PlaylistInput},
};

mod external_ids;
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    isrc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    version_kind: Option<String>,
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
            && self.isrc.as_deref().is_none_or(|value| {
                value.len() <= 20 && catalog::external_ids::normalized_isrc(value).is_some()
            })
            && self
                .version_kind
                .as_deref()
                .is_none_or(|value| valid_label(value, 64))
            && (self.title.is_some()
                || self.recording_id.is_some()
                || self.provider_ref.is_some()
                || self.isrc.is_some())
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

fn hex_digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

fn response<T: Serialize>(status: StatusCode, body: T) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")], Json(body)).into_response()
}

mod preview;
use preview::{create_preview, read_preview};

mod confirm;
use confirm::confirm;

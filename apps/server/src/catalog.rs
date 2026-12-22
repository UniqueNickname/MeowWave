use std::{
    net::SocketAddr,
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    extract::{
        rejection::{PathRejection, QueryRejection},
        ConnectInfo, DefaultBodyLimit, Path, Query, State,
    },
    http::{header, HeaderMap},
    response::{IntoResponse, Response},
    routing::{get, put},
    Json, Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::{Deserialize, Serialize};
use sqlx::{QueryBuilder, SqliteConnection, SqlitePool};
use uuid::Uuid;

use crate::auth::{iso_time, local_peer, open_sealed, require_active, seal, AuthFailure};
use crate::rate_limit::Limiter;

pub(crate) mod admin_mutations;
mod album_identity;
pub(crate) mod artist_evidence;
pub(crate) mod artist_identity;
pub(crate) mod artist_identity_groups;
mod artwork;
pub(crate) mod artwork_override;
pub(crate) mod daily_discovery;
mod embedding_analysis;
mod embeddings;
pub(crate) mod enrichment;
mod local_identity;
pub(crate) use local_identity::configured_root as recommendation_snapshot_root;
pub use local_identity::verified_recommendation_links;
pub(crate) mod manual_metadata;
mod metadata_api;
mod projection;
use projection::Artist;
mod proposals;
mod recommendation_artists;
mod recommendation_hints;
mod recommendation_metadata;
mod recommendation_releases;
mod recommendation_seed;
mod recommendation_tracks;
pub(crate) use recommendation_views::{
    recommendation_display, recommendation_release_cards, recommendation_tracks,
};
mod release_import;
pub(crate) mod release_sync;
mod releases;
mod search;
pub(crate) use search::search_key;
mod sources;

mod track_query;
pub(crate) use track_query::{SELECT_PLACED_TRACK, SELECT_TRACK};

mod recommendation_views;

/// Тело PUT .../embedding — до 2048 float; стандартный лимит каталога (48 KiB) слишком мал.
const EMBEDDING_BODY_LIMIT: usize = 128 * 1024;
/// Batch rate limit публикации векторов на пользователя (docs/EMBEDDINGS.md).
const EMBEDDING_WRITES_PER_WINDOW: u8 = 30;
const EMBEDDING_WINDOW: Duration = Duration::from_secs(60);

pub(crate) struct Catalog {
    database: SqlitePool,
    artist_evidence_flight: crate::metadata::single_flight::SingleFlight,
    cursor_cipher: XChaCha20Poly1305,
    embedding_attempts: Mutex<Limiter<String>>,
    embedding_claim_attempts: Mutex<Limiter<String>>,
    metadata_import_attempts: Mutex<Limiter<String>>,
    discovery_recording_attempts: Mutex<Limiter<String>>,
    discovery_artwork_attempts: Mutex<Limiter<String>>,
    metadata: Option<crate::metadata::MusicBrainz>,
    discovery: Option<crate::metadata::deezer::Deezer>,
    bandcamp: Option<Arc<crate::metadata::bandcamp::Bandcamp>>,
    netease: Option<Arc<crate::metadata::netease::Netease>>,
    monochrome: Option<crate::metadata::monochrome::Monochrome>,
    khinsider: Option<crate::metadata::khinsider::Khinsider>,
    artwork: Option<artwork::ArtworkService>,
    local_identity: local_identity::Runtime,
}

impl Catalog {
    async fn ai_settings(&self) -> Option<crate::ai::Settings> {
        let settings = crate::ai::Settings::read(&self.database).await.ok()?;
        if !settings.usable() {
            return None;
        }
        settings.unlock(&self.cursor_cipher).ok()
    }

    pub(crate) async fn refresh_radio_discovery(
        &self,
        seed: &str,
        recording: bool,
        discovery_id: Option<&str>,
        artist: Option<&str>,
        user: &str,
    ) -> Result<(), AuthFailure> {
        if recording {
            if let Err(error) =
                recommendation_seed::recover(self, seed, discovery_id, artist, user).await
            {
                eprintln!("Recommendation seed recovery failed: {error:?}");
            }
            let (artists, tracks) = tokio::join!(
                recommendation_artists::refresh_for_radio(self, seed, true),
                recommendation_tracks::refresh(self, seed, true),
            );
            artists?;
            tracks
        } else {
            recommendation_artists::refresh_for_radio(self, seed, false).await
        }
    }

    /// Повтор под тем же `Idempotency-Key` не тратит бюджет: счётчик включается только
    /// для записи, которой ещё нет в квитанции.
    fn charge_embedding(&self, user_id: &str) -> Result<(), AuthFailure> {
        self.embedding_attempts
            .lock()
            .map_err(|_| AuthFailure::Unavailable)?
            .consume(
                user_id.to_owned(),
                EMBEDDING_WRITES_PER_WINDOW,
                EMBEDDING_WINDOW,
            )
            .map_err(AuthFailure::RateLimited)
    }

    fn charge_embedding_claim(&self, user_id: &str) -> Result<(), AuthFailure> {
        self.embedding_claim_attempts
            .lock()
            .map_err(|_| AuthFailure::Unavailable)?
            .consume(user_id.to_owned(), 120, EMBEDDING_WINDOW)
            .map_err(AuthFailure::RateLimited)
    }
}

pub(crate) fn router(
    database: SqlitePool,
    cursor_cipher: XChaCha20Poly1305,
) -> (Router, Arc<Catalog>) {
    let contact = std::env::var("MEOWWAVE_MUSICBRAINZ_CONTACT").ok();
    let metadata = match contact.as_deref() {
        Some(contact) => match crate::metadata::MusicBrainz::new(database.clone(), contact) {
            Ok(provider) => {
                eprintln!("MusicBrainz metadata enabled");
                Some(provider)
            }
            Err(error) => {
                eprintln!("MusicBrainz metadata initialization failed: {error}");
                None
            }
        },
        None => {
            eprintln!("MusicBrainz metadata disabled: MEOWWAVE_MUSICBRAINZ_CONTACT is missing");
            None
        }
    };
    let artwork = contact
        .as_deref()
        .and_then(|contact| artwork::ArtworkService::new(contact).ok());
    let discovery = if std::env::var("MEOWWAVE_DEEZER_ENABLED")
        .is_ok_and(|value| matches!(value.to_ascii_lowercase().as_str(), "false" | "0" | "off"))
    {
        None
    } else {
        crate::metadata::deezer::Deezer::with_source_policy(database.clone()).ok()
    };
    eprintln!(
        "Deezer metadata {}",
        if discovery.is_some() {
            "enabled"
        } else {
            "disabled"
        }
    );
    let catalog = Arc::new(Catalog {
        artist_evidence_flight: Default::default(),
        monochrome: crate::metadata::monochrome::Monochrome::new(database.clone()).ok(),
        khinsider: crate::metadata::khinsider::Khinsider::new(database.clone()).ok(),
        bandcamp: crate::metadata::bandcamp::Bandcamp::new(database.clone())
            .ok()
            .map(Arc::new),
        netease: crate::metadata::netease::Netease::new(database.clone())
            .ok()
            .map(Arc::new),
        database,
        cursor_cipher,
        embedding_attempts: Mutex::default(),
        embedding_claim_attempts: Mutex::default(),
        metadata_import_attempts: Mutex::default(),
        discovery_recording_attempts: Mutex::default(),
        discovery_artwork_attempts: Mutex::default(),
        metadata,
        discovery,
        artwork,
        local_identity: local_identity::Runtime::configured(),
    });
    let router = Router::new()
        .route(
            "/v1/catalog/artwork-target/{kind}/{discovery_id}",
            get(artwork::linked_target),
        )
        .route(
            "/v1/admin/artwork/{kind}/{id}/preview/{choice}",
            get(artwork::preview),
        )
        .route(
            "/v1/catalog/releases/{release_id}/artwork-override",
            get(artwork::release_override_artwork),
        )
        .route(
            "/v1/catalog/artists/{artist_id}/artwork",
            get(artwork::artist_artwork),
        )
        .route(
            "/v1/catalog/recordings/{recording_id}/artwork",
            get(artwork::recording_artwork),
        )
        .route(
            "/v1/catalog/releases/{release_id}/artwork",
            get(artwork::get_artwork),
        )
        .merge(metadata_api::recording_routes())
        .route(
            "/v1/catalog/discovery/albums/{provider_id}/import",
            axum::routing::post(metadata_api::import_album),
        )
        .route(
            "/v1/catalog/discovery/artists/{provider_id}/import",
            axum::routing::post(metadata_api::import_artist),
        )
        .route(
            "/v1/catalog/metadata/releases/{mbid}/import",
            axum::routing::post(metadata_api::import_release),
        )
        .route(
            "/v1/catalog/recordings/{recording_id}/metadata/refresh",
            axum::routing::post(metadata_api::refresh_recording),
        )
        .route("/v1/catalog/search", get(search::search_catalog))
        .route("/v1/catalog/local/{kind}/{id}", get(search::entity::read))
        .merge(local_identity::routes())
        .route("/v1/catalog/sources/lookup", get(sources::lookup))
        .route(
            "/v1/catalog/recordings",
            get(list_recordings).post(proposals::propose_recording),
        )
        .route("/v1/catalog/recordings/{recording_id}", get(get_recording))
        .route(
            "/v1/catalog/recordings/{recording_id}/sources",
            get(sources::list),
        )
        .route(
            "/v1/catalog/recordings/{recording_id}/embedding",
            put(embeddings::put_embedding).layer(DefaultBodyLimit::max(EMBEDDING_BODY_LIMIT)),
        )
        .merge(embedding_analysis::routes())
        .route("/v1/catalog/artists/{artist_id}", get(releases::get_artist))
        .route(
            "/v1/catalog/artists/{artist_id}/releases",
            get(releases::list_artist_releases),
        )
        .route(
            "/v1/catalog/releases/{release_id}",
            get(releases::get_release),
        )
        .route(
            "/v1/catalog/releases/{release_id}/recordings",
            get(releases::list_release_recordings),
        )
        .layer(DefaultBodyLimit::max(48 * 1024))
        .with_state(Arc::clone(&catalog));
    (router, catalog)
}

#[derive(Clone, Copy, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Sort {
    #[default]
    Recent,
    Title,
}

impl Sort {
    fn cursor_context(self, user_id: &str) -> String {
        let scope = match self {
            Self::Recent => "recent",
            Self::Title => "title",
        };
        format!("recordings/{scope}/{user_id}")
    }

    fn after(self) -> &'static str {
        match self {
            Self::Recent => {
                " AND (r.added_at, r.id) < (SELECT added_at, id FROM recordings WHERE id = "
            }
            Self::Title => {
                " AND (r.sort_key, r.id) > (SELECT sort_key, id FROM recordings WHERE id = "
            }
        }
    }

    fn order(self) -> &'static str {
        match self {
            Self::Recent => " ORDER BY r.added_at DESC, r.id DESC",
            Self::Title => " ORDER BY r.sort_key, r.id",
        }
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListQuery {
    cursor: Option<String>,
    limit: Option<u16>,
    #[serde(default)]
    sort: Sort,
}

#[derive(sqlx::FromRow)]
pub(crate) struct RecordingRow {
    pub(crate) id: String,
    title: String,
    duration_ms: Option<i64>,
    version_kind: String,
    explicit: Option<bool>,
    added_at: i64,
    artists: String,
    metadata: String,
}

#[derive(Serialize)]
pub(crate) struct Track {
    pub(crate) id: Uuid,
    title: String,
    artists: Vec<Artist>,
    #[serde(skip_serializing_if = "Option::is_none")]
    duration_ms: Option<i64>,
    version_kind: String,
    added_at: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    explicit: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    disc: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    position: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    track_number: Option<String>,
    metadata: projection::TrackMetadata,
}

impl TryFrom<RecordingRow> for Track {
    type Error = AuthFailure;

    fn try_from(row: RecordingRow) -> Result<Self, Self::Error> {
        Ok(Self {
            id: Uuid::parse_str(&row.id).map_err(|_| AuthFailure::Unavailable)?,
            title: row.title,
            artists: serde_json::from_str(&row.artists).map_err(|_| AuthFailure::Unavailable)?,
            duration_ms: row.duration_ms,
            version_kind: row.version_kind,
            added_at: iso_time(row.added_at)?,
            explicit: row.explicit,
            disc: None,
            position: None,
            track_number: None,
            metadata: serde_json::from_str(&row.metadata).map_err(|_| AuthFailure::Unavailable)?,
        })
    }
}

#[derive(Serialize)]
struct TrackPage {
    items: Vec<Track>,
    has_more: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    next_cursor: Option<String>,
}

async fn list_recordings(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    query: Result<Query<ListQuery>, QueryRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Query(query) = query.map_err(|_| AuthFailure::Validation)?;
    let limit = query.limit.unwrap_or(50);
    if !(1..=250).contains(&limit) {
        return Err(AuthFailure::Validation);
    }

    let mut transaction = catalog.database.begin().await?;
    let account = require_active(&mut *transaction, &headers).await?;
    let context = query.sort.cursor_context(&account.user_id);
    let mut select = QueryBuilder::new(SELECT_TRACK);
    select.push(" WHERE r.merged_to IS NULL");
    if let Some(cursor) = query.cursor {
        if cursor.len() > 4096 {
            return Err(AuthFailure::Validation);
        }
        let sealed = URL_SAFE_NO_PAD
            .decode(cursor)
            .map_err(|_| AuthFailure::Validation)?;
        let decoded = open_sealed(&catalog.cursor_cipher, &sealed, context.as_bytes())
            .map_err(|_| AuthFailure::Validation)?;
        let after: Uuid = serde_json::from_value(decoded).map_err(|_| AuthFailure::Validation)?;
        select
            .push(query.sort.after())
            .push_bind(after.to_string())
            .push(")");
    }
    select
        .push(query.sort.order())
        .push(" LIMIT ")
        .push_bind(i64::from(limit) + 1);
    let mut rows = select
        .build_query_as::<RecordingRow>()
        .fetch_all(&mut *transaction)
        .await?;
    transaction.commit().await?;

    let has_more = rows.len() > usize::from(limit);
    rows.truncate(usize::from(limit));
    let items = rows
        .into_iter()
        .map(Track::try_from)
        .collect::<Result<Vec<_>, _>>()?;
    let next_cursor = if has_more {
        let id = items.last().ok_or(AuthFailure::Unavailable)?.id;
        Some(URL_SAFE_NO_PAD.encode(seal(
            &catalog.cursor_cipher,
            &serde_json::json!(id),
            context.as_bytes(),
        )?))
    } else {
        None
    };
    Ok((
        [(header::CACHE_CONTROL, "no-store")],
        Json(TrackPage {
            items,
            has_more,
            next_cursor,
        }),
    )
        .into_response())
}

async fn get_recording(
    ConnectInfo(source): ConnectInfo<SocketAddr>,
    State(catalog): State<Arc<Catalog>>,
    headers: HeaderMap,
    path: Result<Path<Uuid>, PathRejection>,
) -> Result<Response, AuthFailure> {
    local_peer(source)?;
    let Path(recording_id) = path.map_err(|_| AuthFailure::Validation)?;
    let mut transaction = catalog.database.begin().await?;
    require_active(&mut *transaction, &headers).await?;
    let track = resolve_track(&mut transaction, &recording_id.to_string())
        .await?
        .ok_or(AuthFailure::TrackNotFound)?;
    transaction.commit().await?;
    Ok(([(header::CACHE_CONTROL, "no-store")], Json(track)).into_response())
}

pub(crate) async fn resolve_track(
    database: &mut SqliteConnection,
    recording_id: &str,
) -> Result<Option<Track>, AuthFailure> {
    // UNION visits each redirect once, even if an inconsistent chain has a cycle.
    let mut select = QueryBuilder::new("WITH RECURSIVE chain(id) AS (SELECT ");
    select.push_bind(recording_id).push(
        " UNION SELECT r.merged_to FROM recordings r
          JOIN chain ON chain.id = r.id WHERE r.merged_to IS NOT NULL) ",
    );
    select
        .push(SELECT_TRACK)
        .push(" JOIN chain ON chain.id = r.id WHERE r.merged_to IS NULL");
    let row = select
        .build_query_as::<RecordingRow>()
        .fetch_optional(database)
        .await?;
    row.map(Track::try_from).transpose()
}

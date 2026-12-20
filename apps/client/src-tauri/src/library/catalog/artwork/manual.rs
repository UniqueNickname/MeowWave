//! Artwork administrator transport and profile-scoped image cache.
use std::{fmt::Write as _, io::Cursor, time::Duration};

use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use reqwest::StatusCode;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::State;
use uuid::Uuid;
use zeroize::Zeroizing;

use meowwave_native_music::artwork_upload::SIZE_LIMIT;

use super::{data_url, fetch, files, shared, AuthClient, AuthError, Outcome};
use crate::{
    auth::{api::server_url, endpoint},
    library::{
        local_profile::{hold_profile_scope, profile_scope, ProfileScope},
        profile_db::open_database,
    },
};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Kind {
    Artist,
    Release,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Target {
    kind: Kind,
    id: Uuid,
}

impl Target {
    pub(super) fn release(id: Uuid) -> Self {
        Self {
            kind: Kind::Release,
            id,
        }
    }

    fn path(self) -> String {
        let kind = match self.kind {
            Kind::Artist => "artist",
            Kind::Release => "release",
        };
        format!("v1/admin/artwork/{kind}/{}", self.id)
    }

    fn cache(self) -> String {
        let kind = match self.kind {
            Kind::Artist => "artists",
            Kind::Release => "releases",
        };
        format!("manual/{kind}/{}", self.id)
    }

    fn preview_path(self) -> String {
        match self.kind {
            Kind::Artist => format!("v1/catalog/artists/{}/artwork", self.id),
            Kind::Release => format!("v1/catalog/releases/{}/artwork-override", self.id),
        }
    }
}

#[derive(Deserialize, sqlx::FromRow)]
struct Cache {
    revision: i64,
    locked: bool,
    selected: Option<String>,
}

#[derive(Deserialize)]
struct Remote {
    #[serde(flatten)]
    cache: Cache,
    grant: Option<shared::Grant>,
}

#[derive(Serialize)]
pub(crate) struct Display {
    pub(crate) artwork: Option<String>,
    pub(crate) locked: bool,
}

#[tauri::command]
pub(crate) async fn catalog_artwork_admin_read(
    state: State<'_, AuthClient>,
    target: Target,
) -> Result<Value, AuthError> {
    admin_read(&state, target).await
}

async fn admin_read(state: &AuthClient, target: Target) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(state, &target.path(), 8192, |url| state.http.get(url))
        .await
}

#[tauri::command]
pub(crate) async fn catalog_artwork_admin_write(
    state: State<'_, AuthClient>,
    target: Target,
    change: Value,
    request_id: Uuid,
) -> Result<Value, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(&state, &target.path(), 8192, |url| {
            state
                .http
                .put(url)
                .header("Idempotency-Key", request_id.to_string())
                .json(&change)
        })
        .await
}

#[tauri::command]
pub(crate) async fn catalog_artwork_admin_preview(
    state: State<'_, AuthClient>,
    target: Target,
    choice: String,
) -> Result<Option<String>, AuthError> {
    if !matches!(
        choice.as_str(),
        "caa_edition" | "caa_group" | "deezer_edition" | "deezer_artist"
    ) {
        return Err(AuthError::ValidationFailed);
    }
    let scope = profile_scope(&state).await?;
    let path = format!("{}/preview/{choice}", target.path());
    let output = provider_image(&state, &path).await?;
    hold_profile_scope(&state, &scope).await?;
    Ok(output.as_deref().and_then(data_url))
}

async fn provider_image(state: &AuthClient, path: &str) -> Result<Option<Vec<u8>>, AuthError> {
    let request = {
        let current = state.lock_session().await;
        let session = current.as_ref().ok_or(AuthError::AuthSessionExpired)?;
        let target = endpoint(&session.origin, path)?;
        state
            .http
            .get(target)
            .bearer_auth(session.access.as_str())
            .timeout(Duration::from_secs(9))
    };
    match fetch(request).await {
        Outcome::Image(bytes, _) => Ok(Some(bytes)),
        Outcome::Denied => Err(AuthError::AuthSessionExpired),
        Outcome::Unavailable => Err(AuthError::UnexpectedResponse),
        Outcome::Missing | Outcome::Unchanged => Ok(None),
    }
}

#[derive(Deserialize)]
struct WriteGrant {
    endpoint: String,
    ticket: String,
}

#[tauri::command]
pub(crate) async fn catalog_artwork_admin_upload(
    state: State<'_, AuthClient>,
    target: Target,
    revision: i64,
    image: String,
    request_id: Uuid,
) -> Result<Value, AuthError> {
    if image.len() as u64 > SIZE_LIMIT.div_ceil(3) * 4 || revision < 0 {
        return Err(AuthError::ValidationFailed);
    }
    let bytes = STANDARD
        .decode(image)
        .map_err(|_| AuthError::ValidationFailed)?;
    if bytes.is_empty() || bytes.len() as u64 > SIZE_LIMIT || image_format(&bytes).is_none() {
        return Err(AuthError::ValidationFailed);
    }
    let scope = profile_scope(&state).await?;
    let mut digest = String::with_capacity(64);
    for byte in Sha256::digest(&bytes) {
        write!(&mut digest, "{byte:02x}").expect("String write");
    }
    let grant: WriteGrant = {
        let mut current = state.lock_session().await;
        let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
        session
            .request_json(&state, "v1/admin/artwork/upload-ticket", 8192, |url| {
                state
                    .http
                    .post(url)
                    .header("Idempotency-Key", request_id.to_string())
                    .json(
                        &json!({"target":target,"revision":revision,"size_bytes":bytes.len(),
                    "digest":digest}),
                    )
            })
            .await?
    };
    let ticket = Zeroizing::new(grant.ticket);
    if ticket.len() > 4096 {
        return Err(AuthError::UnexpectedResponse);
    }
    let origin = server_url(&grant.endpoint)?;
    if origin.path() != "/" {
        return Err(AuthError::UnexpectedResponse);
    }
    let url = origin
        .join("v1/objects/artwork/override")
        .map_err(|_| AuthError::UnexpectedResponse)?;
    hold_profile_scope(&state, &scope).await?;
    let http = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(28))
        .build()
        .map_err(|_| AuthError::UnexpectedResponse)?;
    let result = http
        .put(url)
        .bearer_auth(ticket.as_str())
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .body(bytes)
        .send()
        .await
        .map_err(|_| AuthError::UnexpectedResponse)?;
    hold_profile_scope(&state, &scope).await?;
    match result.status() {
        StatusCode::OK => admin_read(&state, target).await,
        StatusCode::CONFLICT => Err(AuthError::SyncConflict),
        StatusCode::UNPROCESSABLE_ENTITY
        | StatusCode::BAD_REQUEST
        | StatusCode::PAYLOAD_TOO_LARGE => Err(AuthError::ValidationFailed),
        _ => Err(AuthError::UnexpectedResponse),
    }
}

fn image_format(bytes: &[u8]) -> Option<ImageFormat> {
    image::guess_format(bytes).ok().filter(|format| {
        matches!(
            format,
            ImageFormat::Jpeg | ImageFormat::Png | ImageFormat::WebP
        )
    })
}

fn thumbnail(value: String) -> Option<Vec<u8>> {
    let (_, base64) = value.split_once(',')?;
    let bytes = STANDARD.decode(base64).ok()?;
    if bytes.is_empty() || bytes.len() as u64 > SIZE_LIMIT {
        return None;
    }
    let mut reader = ImageReader::with_format(Cursor::new(&bytes), image_format(&bytes)?);
    let mut limit = Limits::default();
    limit.max_alloc = Some(64 * 1024 * 1024);
    limit.max_image_width = Some(4096);
    limit.max_image_height = Some(4096);
    reader.limits(limit);
    let image = reader.decode().ok()?.thumbnail(256, 256);
    let mut encoded = Cursor::new(Vec::new());
    image.write_to(&mut encoded, ImageFormat::WebP).ok()?;
    let bytes = encoded.into_inner();
    data_url(&bytes).map(|_| bytes)
}

async fn read_remote(state: &AuthClient, target: Target) -> Result<Remote, AuthError> {
    let mut current = state.lock_session().await;
    let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
    session
        .request_json(state, "v1/storage/artwork-override-ticket", 8192, |url| {
            state.http.post(url).json(&target)
        })
        .await
}

async fn cached(
    state: &AuthClient,
    scope: &ProfileScope,
    base: &str,
    cache: &Cache,
) -> Result<Option<String>, AuthError> {
    if cache.selected.is_none() {
        return Ok(None);
    }
    let path = scope.path.clone();
    let key = format!("{base}/{}", cache.revision);
    let bytes = tauri::async_runtime::spawn_blocking(move || files::cache_read(&path, &key))
        .await
        .ok()
        .flatten();
    hold_profile_scope(state, scope).await?;
    Ok(bytes.as_deref().and_then(data_url))
}

#[tauri::command]
pub(crate) async fn catalog_artwork_override(
    state: State<'_, AuthClient>,
    target: Target,
    local_only: bool,
    full_size: bool,
) -> Result<Display, AuthError> {
    display(&state, target, local_only, full_size).await
}

pub(super) async fn display(
    state: &AuthClient,
    target: Target,
    local_only: bool,
    full_size: bool,
) -> Result<Display, AuthError> {
    let scope = profile_scope(state).await?;
    let base = target.cache();
    let remote = if local_only {
        None
    } else {
        match read_remote(state, target).await {
            Ok(remote) => Some(remote),
            Err(
                error @ (AuthError::AuthForbidden
                | AuthError::AuthSessionRevoked
                | AuthError::DeviceRevoked
                | AuthError::AccountBlocked
                | AuthError::AccountDeleted),
            ) => {
                return Err(error);
            }
            Err(_) => None,
        }
    };
    let Some(remote) = remote else {
        let _lease = hold_profile_scope(state, &scope).await?;
        let mut db = open_database(&scope.path).await?;
        let cache: Option<Cache> = sqlx::query_as(
            "SELECT revision,locked,selected FROM catalog_artwork_override_cache WHERE cache_key=?",
        )
        .bind(&base)
        .fetch_optional(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
        drop(db);
        drop(_lease);
        let Some(cache) = cache else {
            return Ok(Display {
                artwork: None,
                locked: false,
            });
        };
        return Ok(Display {
            artwork: cached(state, &scope, &base, &cache).await?,
            locked: cache.locked,
        });
    };
    let cache = remote.cache;
    if cache.revision > 0 {
        let _lease = hold_profile_scope(state, &scope).await?;
        let mut db = open_database(&scope.path).await?;
        sqlx::query(
            "INSERT INTO catalog_artwork_override_cache VALUES (?,?,?,?)
             ON CONFLICT(cache_key) DO UPDATE SET revision=excluded.revision,
               locked=excluded.locked,selected=excluded.selected
             WHERE catalog_artwork_override_cache.revision <= excluded.revision",
        )
        .bind(&base)
        .bind(cache.revision)
        .bind(cache.locked)
        .bind(&cache.selected)
        .execute(&mut db)
        .await
        .map_err(|_| AuthError::SyncStorageUnavailable)?;
    }
    if cache.selected.is_none() {
        return Ok(Display {
            artwork: None,
            locked: cache.locked,
        });
    }
    let prior = cached(state, &scope, &base, &cache).await?;
    if prior.is_some() && (!full_size || remote.grant.is_none()) {
        return Ok(Display {
            artwork: prior,
            locked: cache.locked,
        });
    }
    let mut original = None;
    let bytes = if let Some(grant) = remote.grant {
        original = shared::transfer(grant).await;
        if let Some(value) = original.clone() {
            tauri::async_runtime::spawn_blocking(move || thumbnail(value))
                .await
                .ok()
                .flatten()
        } else {
            None
        }
    } else if cache.selected.as_deref() == Some("upload") {
        None
    } else {
        provider_image(state, &target.preview_path())
            .await
            .ok()
            .flatten()
    };
    let Some(bytes) = bytes else {
        hold_profile_scope(state, &scope).await?;
        return Ok(Display {
            artwork: prior,
            locked: cache.locked,
        });
    };
    let artwork = if full_size {
        original.or_else(|| data_url(&bytes))
    } else {
        data_url(&bytes)
    };
    let path = scope.path.clone();
    let key = format!("{base}/{}", cache.revision);
    let _lease = hold_profile_scope(state, &scope).await?;
    let _ =
        tauri::async_runtime::spawn_blocking(move || files::cache_write(&path, &key, &bytes)).await;
    Ok(Display {
        artwork,
        locked: cache.locked,
    })
}

#[derive(Deserialize)]
struct Linked {
    id: Option<Uuid>,
}

#[tauri::command]
pub(crate) async fn catalog_artwork_target(
    state: State<'_, AuthClient>,
    kind: Kind,
    discovery_id: String,
    local_only: bool,
) -> Result<Option<Uuid>, AuthError> {
    if !(1..=20).contains(&discovery_id.len())
        || discovery_id.starts_with('0')
        || !discovery_id.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(AuthError::ValidationFailed);
    }
    let scope = profile_scope(&state).await?;
    let key = match kind {
        Kind::Artist => "artist",
        Kind::Release => "release",
    };
    let cache = match kind {
        Kind::Artist => {
            "SELECT entity_id FROM cached_entities WHERE
           (kind='follow_artist' AND json_extract(payload,'$.artist.discovery_id')=?1)
           OR (kind='follow_artist_identity' AND json_extract(payload,'$.discovery_id')=?1)
           ORDER BY entity_id LIMIT 2"
        }
        Kind::Release => {
            "SELECT entity_id FROM cached_entities WHERE
           kind='release' AND json_extract(payload,'$.release.discovery_id')=?1
           ORDER BY entity_id LIMIT 2"
        }
    };
    let matches: Vec<String> = {
        let _lease = hold_profile_scope(&state, &scope).await?;
        let mut db = open_database(&scope.path).await?;
        sqlx::query_scalar(cache)
            .bind(&discovery_id)
            .fetch_all(&mut db)
            .await
            .map_err(|_| AuthError::SyncStorageUnavailable)?
    };
    if let Some(first) = matches
        .first()
        .filter(|first| matches.iter().all(|m| m == *first))
    {
        return Ok(Uuid::parse_str(first).ok());
    }
    if local_only {
        return Ok(None);
    }
    let target = format!("v1/catalog/artwork-target/{key}/{discovery_id}");
    let result: Linked = {
        let mut current = state.lock_session().await;
        let session = current.as_mut().ok_or(AuthError::AuthSessionExpired)?;
        session
            .request_json(&state, &target, 4096, |url| state.http.get(url))
            .await?
    };
    hold_profile_scope(&state, &scope).await?;
    Ok(result.id)
}

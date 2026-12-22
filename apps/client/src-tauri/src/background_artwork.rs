//! Shared background-only images. Requesting artwork is independent of
//! generating it; non-Windows clients never invoke a model.
use crate::{
    auth::{api::server_url, AuthClient, AuthError},
    library::{
        catalog::artwork::shared::{transfer, Grant},
        local_profile::{hold_profile_scope, profile_scope, ProfileScope},
    },
};
use base64::{engine::general_purpose::STANDARD, Engine};
use image::{ImageFormat, ImageReader, Limits};
use serde::Deserialize;
use serde_json::json;
use sha2::{Digest, Sha256};
use std::{io::Cursor, time::Duration};
use tauri::{AppHandle, Manager, State};
use tokio::sync::watch;
use zeroize::Zeroizing;
mod cache;
#[cfg(windows)]
mod worker;

const LIMIT: usize = 8 * 1024 * 1024;

fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}
fn data_url(bytes: &[u8]) -> String {
    format!("data:image/webp;base64,{}", STANDARD.encode(bytes))
}
fn decode(value: &str) -> Option<Vec<u8>> {
    let (prefix, encoded) = value.split_once(";base64,")?;
    if encoded.len() > LIMIT.div_ceil(3) * 4
        || !matches!(
            prefix,
            "data:image/jpeg" | "data:image/png" | "data:image/webp"
        )
    {
        return None;
    }
    let bytes = STANDARD.decode(encoded).ok()?;
    if bytes.is_empty() || bytes.len() > LIMIT {
        return None;
    }
    let format = image::guess_format(&bytes).ok()?;
    if !matches!(
        (prefix, format),
        ("data:image/jpeg", ImageFormat::Jpeg)
            | ("data:image/png", ImageFormat::Png)
            | ("data:image/webp", ImageFormat::WebP)
    ) {
        return None;
    }
    Some(bytes)
}

fn bitmap(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), image::guess_format(bytes).ok()?);
    let mut limits = Limits::default();
    limits.max_alloc = Some(64 * 1024 * 1024);
    limits.max_image_width = Some(2048);
    limits.max_image_height = Some(2048);
    reader.limits(limits);
    reader.decode().ok()
}

#[derive(Deserialize)]
struct Upload {
    endpoint: String,
    ticket: String,
}
#[derive(Deserialize)]
struct Demand {
    grant: Option<Grant>,
    upload: Option<Upload>,
}

fn matching_session<'a>(
    current: &'a mut Option<crate::auth::Session>,
    state: &AuthClient,
    scope: &ProfileScope,
) -> Result<&'a mut crate::auth::Session, AuthError> {
    current
        .as_mut()
        .filter(|session| {
            session.can_read_offline()
                && session.device == scope.device
                && crate::library::profile_db::profile_path(
                    &state.data_root,
                    &session.origin,
                    session.user.id,
                ) == scope.path
        })
        .ok_or(AuthError::AuthSessionExpired)
}

async fn upload(
    state: &AuthClient,
    scope: &ProfileScope,
    grant: Upload,
    bytes: Vec<u8>,
) -> Result<(), AuthError> {
    let ticket = Zeroizing::new(grant.ticket);
    if ticket.len() > 4096 {
        return Err(AuthError::UnexpectedResponse);
    }
    let origin = server_url(&grant.endpoint)?;
    if origin.path() != "/" {
        return Err(AuthError::UnexpectedResponse);
    }
    let url = origin
        .join("v1/objects/artwork/background")
        .map_err(|_| AuthError::UnexpectedResponse)?;
    hold_profile_scope(state, scope).await?;
    let client = reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(3))
        .timeout(Duration::from_secs(25))
        .build()
        .map_err(|_| AuthError::UnexpectedResponse)?;
    let result = client
        .put(url)
        .bearer_auth(ticket.as_str())
        .header(reqwest::header::CONTENT_TYPE, "application/octet-stream")
        .body(bytes)
        .send()
        .await
        .map_err(|_| AuthError::UnexpectedResponse)?;
    hold_profile_scope(state, scope).await?;
    if result.status().is_success() {
        Ok(())
    } else {
        Err(AuthError::UnexpectedResponse)
    }
}

async fn resolve(
    state: &AuthClient,
    scope: &ProfileScope,
    bytes: Vec<u8>,
    pin: bool,
    lookup_only: bool,
) -> Result<Option<String>, AuthError> {
    let key = digest(&bytes);
    let path = scope.path.clone();
    let lookup = key.clone();
    if let Some(cached) =
        tauri::async_runtime::spawn_blocking(move || cache::read(&path, &lookup, pin))
            .await
            .ok()
            .flatten()
    {
        hold_profile_scope(state, scope).await?;
        return Ok(Some(data_url(&cached)));
    }
    // Only a requested downloaded track gets a durable pending cache intent.
    // Nothing is prefetched merely because an audio file was downloaded.
    if pin && !lookup_only {
        let path = scope.path.clone();
        let key = key.clone();
        let original = bytes.clone();
        let _ =
            tauri::async_runtime::spawn_blocking(move || cache::pending(&path, &key, &original))
                .await;
    }
    let result: Demand = {
        let mut current = state.lock_session().await;
        let session = matching_session(&mut current, state, scope)?;
        session
            .request_json(
                state,
                "v1/storage/background-artwork/request",
                8192,
                |url| {
                    state
                        .http
                        .post(url)
                        .json(&json!({"source_digest":key,"size_bytes":bytes.len(),"lookup_only":lookup_only}))
                },
            )
            .await?
    };
    hold_profile_scope(state, scope).await?;
    if let Some(grant) = result.grant {
        if let Some(output) = transfer(grant).await.and_then(|value| decode(&value)) {
            let path = scope.path.clone();
            let key = key.clone();
            let output = tauri::async_runtime::spawn_blocking(move || {
                let image = bitmap(&output)?;
                if image::guess_format(&output).ok() != Some(ImageFormat::WebP)
                    || image.width().max(image.height()) < 512
                {
                    return None;
                }
                cache::save(&path, &key, &output, pin);
                Some(output)
            })
            .await
            .ok()
            .flatten();
            hold_profile_scope(state, scope).await?;
            return Ok(output.map(|bytes| data_url(&bytes)));
        }
    } else if let Some(grant) = result.upload.filter(|_| !lookup_only) {
        upload(state, scope, grant, bytes).await?;
    }
    Ok(None)
}

#[tauri::command]
pub(crate) async fn ambient_background_variant(
    state: State<'_, AuthClient>,
    artwork: String,
    pin: bool,
) -> Result<Option<String>, AuthError> {
    let scope = profile_scope(&state).await?;
    let input = tauri::async_runtime::spawn_blocking(move || {
        let bytes = decode(&artwork)?;
        let image = bitmap(&bytes)?;
        Some((bytes, image.width().max(image.height()) >= 1536, artwork))
    })
    .await
    .ok()
    .flatten();
    let Some((bytes, sufficiently_large, artwork)) = input else {
        return Ok(None);
    };
    if sufficiently_large {
        return Ok(Some(artwork));
    }

    resolve(&state, &scope, bytes, pin, false).await
}

// Ready-only offline cache backfill: do not generate for downloads that were
// never displayed. A bounded page from the local inventory is checked each
// pass; priority is given to explicit, persistent pending requests.
async fn cache_downloaded(
    state: &AuthClient,
    scope: &ProfileScope,
    cursor: &mut String,
) -> Result<bool, AuthError> {
    let mut db = crate::library::profile_db::open_database(&scope.path).await?;
    let ids: Vec<String> = sqlx::query_scalar(
        "SELECT recording_id FROM managed_audio WHERE recording_id>? ORDER BY recording_id LIMIT 8",
    )
    .bind(cursor.as_str())
    .fetch_all(&mut db)
    .await
    .map_err(|_| AuthError::SyncStorageUnavailable)?;
    drop(db);
    if ids.is_empty() {
        cursor.clear();
        return Ok(false);
    }
    for id in ids {
        let artwork = crate::library::catalog::artwork::local_image(
            state,
            scope,
            &format!("recordings/{id}"),
        )
        .await?;
        if let Some(bytes) = artwork.as_deref().and_then(decode) {
            resolve(state, scope, bytes, true, true).await?;
        }
        *cursor = id;
    }
    Ok(true)
}

pub(crate) async fn synchronize(app: AppHandle, mut stop: watch::Receiver<bool>) {
    let mut ticks = tokio::time::interval(Duration::from_secs(15));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut current_scope = None;
    let mut cursor = String::new();
    let mut next_scan = std::time::Instant::now();
    loop {
        tokio::select! {biased; _=stop.changed()=>return, _=ticks.tick()=>{}}
        let auth = app.state::<AuthClient>();
        let Ok(scope) = profile_scope(&auth).await else {
            current_scope = None;
            continue;
        };
        if current_scope.as_ref() != Some(&scope) {
            current_scope = Some(scope.clone());
            cursor.clear();
            next_scan = std::time::Instant::now();
        }
        let path = scope.path.clone();
        let next = tauri::async_runtime::spawn_blocking(move || cache::next_pending(&path))
            .await
            .ok()
            .flatten();
        if let Some(bytes) = next {
            tokio::select! {biased; _=stop.changed()=>return, _=resolve(&auth,&scope,bytes,true,false)=>{}}
        }
        if std::time::Instant::now() >= next_scan {
            let checked = tokio::select! {biased; _=stop.changed()=>return, result=cache_downloaded(&auth,&scope,&mut cursor)=>result};
            if !matches!(checked, Ok(true)) {
                next_scan = std::time::Instant::now()
                    + Duration::from_secs(if checked.is_ok() { 1800 } else { 60 });
            }
        }
    }
}

#[cfg(windows)]
pub(crate) async fn generate(app: AppHandle, mut stop: watch::Receiver<bool>) {
    let mut ticks = tokio::time::interval(Duration::from_secs(4));
    ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        tokio::select! {biased; _=stop.changed()=>return,_=ticks.tick()=>{}}
        let auth = app.state::<AuthClient>();
        tokio::select! {biased; _=stop.changed()=>return,_=worker::pass(&auth)=>{}}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn refuses_non_raster_or_mismatched_data_urls() {
        assert!(decode("data:image/svg+xml;base64,PHN2Zy8+").is_none());
        assert!(decode("data:image/png;base64,SGVsbG8=").is_none());
        assert!(decode("https://example.com/artwork").is_none());
    }
}

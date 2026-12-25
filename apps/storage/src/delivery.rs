use std::{
    fs::File,
    io::{self, Seek, SeekFrom},
    net::SocketAddr,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};

use axum::{
    body::Body,
    extract::{Path, State},
    http::{header, HeaderMap, HeaderValue, Method, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, put},
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use ed25519_dalek::{Signature, VerifyingKey};
use serde::Deserialize;
use serde_json::json;
use tokio::{io::AsyncReadExt, sync::OwnedSemaphorePermit};

use super::{
    connection::{client, decode, server_origin, Credentials},
    hash_file, safe_metadata,
    session::Session,
    valid_digest, Result, Storage,
};

mod artwork_override;

const MAX_ARTWORK: u64 = 8 * 1024 * 1024;
const MAX_LYRICS: u64 = 2 * 1024 * 1024;
const TTL_MS: i64 = 60_000;

struct ReadState {
    storage: Arc<Storage>,
    credentials: Arc<Credentials>,
    session: Arc<Session>,
    http: reqwest::Client,
}

#[derive(Deserialize)]
struct Claims {
    issuer: String,
    scope: String,
    asset_id: String,
    #[serde(default)]
    audio_object_key: Option<String>,
    node_id: String,
    generation: i64,
    object_key: String,
    size_bytes: u64,
    mime_type: String,
    expires_at_ms: i64,
}

#[derive(Deserialize)]
struct Authorized {
    size_bytes: u64,
    mime_type: String,
}

pub(super) fn public_key(value: &str) -> Option<VerifyingKey> {
    let bytes: [u8; 32] = URL_SAFE_NO_PAD.decode(value).ok()?.try_into().ok()?;
    VerifyingKey::from_bytes(&bytes).ok()
}

fn verify(ticket: &str, credentials: &Credentials, kind: &str, digest: &str) -> Option<Claims> {
    if ticket.len() > 4096 || !valid_digest(digest) {
        return None;
    }
    let (message, signature) = ticket.rsplit_once('.')?;
    let payload = message.strip_prefix("mw-storage-v1.")?;
    let signature = Signature::from_slice(&URL_SAFE_NO_PAD.decode(signature).ok()?).ok()?;
    public_key(&credentials.read_public_key)?
        .verify_strict(message.as_bytes(), &signature)
        .ok()?;
    let claims: Claims = serde_json::from_slice(&URL_SAFE_NO_PAD.decode(payload).ok()?).ok()?;
    let now = i64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .ok()?
            .as_millis(),
    )
    .ok()?;
    let valid_media = match kind {
        "audio" | "cache" => {
            claims.scope
                == (if kind == "cache" {
                    "cache:read"
                } else {
                    "audio:read"
                })
                && claims.size_bytes > 0
                && i64::try_from(claims.size_bytes).is_ok()
                && matches!(
                    claims.mime_type.as_str(),
                    "audio/mp4"
                        | "audio/flac"
                        | "audio/mpeg"
                        | "audio/wav"
                        | "audio/aac"
                        | "audio/ogg"
                )
        }
        "artwork" => {
            matches!(claims.scope.as_str(), "artwork:read" | "background:read")
                && (1..=MAX_ARTWORK).contains(&claims.size_bytes)
                && matches!(
                    claims.mime_type.as_str(),
                    "image/jpeg" | "image/png" | "image/webp"
                )
        }
        "lyrics" => {
            claims.scope == "lyrics:read"
                && (1..=MAX_LYRICS).contains(&claims.size_bytes)
                && claims.mime_type == "application/json"
                && uuid::Uuid::parse_str(&claims.asset_id).is_ok()
                && claims.audio_object_key.as_deref().is_some_and(valid_digest)
        }
        _ => false,
    };
    (claims.issuer == credentials.read_public_key
        && valid_media
        && claims.node_id == credentials.node_id
        && claims.generation == credentials.generation
        && claims.object_key == digest
        && claims.expires_at_ms > now
        && claims.expires_at_ms <= now + TTL_MS)
        .then_some(claims)
}

fn bearer(headers: &HeaderMap) -> Option<&str> {
    let mut values = headers.get_all(header::AUTHORIZATION).iter();
    let (scheme, ticket) = values.next()?.to_str().ok()?.split_once(' ')?;
    (values.next().is_none() && scheme.eq_ignore_ascii_case("Bearer")).then_some(ticket)
}

fn range(value: &str, size: u64) -> Option<(u64, u64)> {
    let (first, last) = value.strip_prefix("bytes=")?.split_once('-')?;
    if size == 0 || last.contains(',') {
        return None;
    }
    let parse = |value: &str| {
        if value.is_empty() || !value.bytes().all(|byte| byte.is_ascii_digit()) {
            None
        } else {
            value.parse::<u64>().ok()
        }
    };
    if first.is_empty() {
        let suffix = parse(last)?;
        return (suffix > 0).then_some((size.saturating_sub(suffix), size - 1));
    }
    let start = parse(first)?;
    let end = if last.is_empty() {
        size - 1
    } else {
        parse(last)?.min(size - 1)
    };
    (start <= end && start < size).then_some((start, end))
}

fn no_store(status: StatusCode) -> Response {
    (status, [(header::CACHE_CONTROL, "no-store")]).into_response()
}

fn invalid_range(size: u64) -> Response {
    (
        StatusCode::RANGE_NOT_SATISFIABLE,
        [
            (header::CACHE_CONTROL, "no-store".to_owned()),
            (header::CONTENT_RANGE, format!("bytes */{size}")),
        ],
    )
        .into_response()
}

fn open_verified(path: &std::path::Path, digest: &str, size: u64) -> io::Result<File> {
    let metadata = safe_metadata(path)?;
    if !metadata.is_file() || metadata.len() != size {
        return Err(io::Error::other("invalid object"));
    }
    let mut file = File::open(path)?;
    if hash_file(&mut file)? != (digest.to_owned(), size) {
        return Err(io::Error::other("invalid digest"));
    }
    Ok(file)
}

async fn read(
    State(state): State<Arc<ReadState>>,
    Path((kind, digest)): Path<(String, String)>,
    method: Method,
    headers: HeaderMap,
) -> Response {
    let Some(ticket) = bearer(&headers) else {
        return no_store(StatusCode::UNAUTHORIZED);
    };
    let Some(claims) = verify(ticket, &state.credentials, &kind, &digest) else {
        return no_store(StatusCode::FORBIDDEN);
    };
    let Ok(permit) = state.storage.read_slots.clone().try_acquire_owned() else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let endpoint = match server_origin(&state.credentials.server) {
        Ok(origin) => match origin.join("/v1/storage/read/authorize") {
            Ok(url) => url,
            Err(_) => return no_store(StatusCode::SERVICE_UNAVAILABLE),
        },
        Err(_) => return no_store(StatusCode::SERVICE_UNAVAILABLE),
    };
    let response = state
        .http
        .post(endpoint)
        .bearer_auth(&state.credentials.credential)
        .json(&json!({
            "generation": state.credentials.generation,
            "object_key": digest,
            "ticket": ticket,
        }))
        .send()
        .await;
    let Ok(response) = response else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    if !response.status().is_success() {
        return no_store(StatusCode::FORBIDDEN);
    }
    let Ok(authorized) = decode::<Authorized>(response).await else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    if authorized.size_bytes != claims.size_bytes || authorized.mime_type != claims.mime_type {
        return no_store(StatusCode::FORBIDDEN);
    }
    let size = claims.size_bytes;
    let path = if kind == "cache" {
        let Ok(path) = state.storage.cache_read_path(&digest, size).await else {
            let _ = state
                .storage
                .invalidate_cache(&state.http, &state.credentials, &digest)
                .await;
            return no_store(StatusCode::NOT_FOUND);
        };
        path
    } else if kind == "lyrics" {
        let Some(audio_digest) = claims.audio_object_key.as_deref() else {
            return no_store(StatusCode::FORBIDDEN);
        };
        let Ok(path) = state
            .storage
            .lyrics_object_path(&claims.asset_id, audio_digest)
            .await
        else {
            return no_store(StatusCode::NOT_FOUND);
        };
        path
    } else {
        let stored: Option<i64> = match sqlx::query_scalar(
            "SELECT size_bytes FROM staged_objects
             WHERE kind = ? AND digest = ? AND state = 'verified_bytes'",
        )
        .bind(&kind)
        .bind(&digest)
        .fetch_optional(&state.storage.database)
        .await
        {
            Ok(stored) => stored,
            Err(_) => return no_store(StatusCode::SERVICE_UNAVAILABLE),
        };
        if stored != Some(size as i64) {
            return no_store(StatusCode::NOT_FOUND);
        }
        let Ok(path) = state.storage.object_path(&kind, &digest).await else {
            return no_store(StatusCode::NOT_FOUND);
        };
        path
    };
    let etag = format!("\"{digest}\"");
    let matches_if_range = headers
        .get(header::IF_RANGE)
        .is_none_or(|value| value.to_str().ok() == Some(etag.as_str()));
    let (start, end, partial) = if let Some(value) =
        headers.get(header::RANGE).filter(|_| matches_if_range)
    {
        if headers.get_all(header::RANGE).iter().count() != 1 {
            return invalid_range(size);
        }
        let Some((start, end)) = value.to_str().ok().and_then(|value| range(value, size)) else {
            return invalid_range(size);
        };
        (start, end, true)
    } else {
        (0, size - 1, false)
    };
    let verified_digest = digest.clone();
    let opened = tokio::task::spawn_blocking(move || {
        let mut file = open_verified(&path, &verified_digest, size)?;
        file.seek(SeekFrom::Start(start))?;
        Ok::<File, io::Error>(file)
    })
    .await;
    let Ok(Ok(file)) = opened else {
        if kind == "cache" {
            let _ = state
                .storage
                .invalidate_cache(&state.http, &state.credentials, &digest)
                .await;
        }
        return no_store(StatusCode::NOT_FOUND);
    };
    let length = end - start + 1;
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        stream_file(file, length, permit)
    };
    let mut response = Response::new(body);
    *response.status_mut() = if partial {
        StatusCode::PARTIAL_CONTENT
    } else {
        StatusCode::OK
    };
    let output = response.headers_mut();
    output.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    output.insert(header::ACCEPT_RANGES, HeaderValue::from_static("bytes"));
    output.insert(
        header::ETAG,
        HeaderValue::from_str(&etag).expect("digest ETag"),
    );
    output.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_str(&claims.mime_type).expect("validated MIME"),
    );
    output.insert(header::CONTENT_LENGTH, HeaderValue::from(length));
    if partial {
        output.insert(
            header::CONTENT_RANGE,
            HeaderValue::from_str(&format!("bytes {start}-{end}/{size}")).expect("numeric range"),
        );
    }
    response
}

fn stream_file(file: File, length: u64, permit: OwnedSemaphorePermit) -> Body {
    let state = (tokio::fs::File::from_std(file), length, permit);
    let stream = futures_util::stream::try_unfold(state, |(mut file, left, permit)| async move {
        if left == 0 {
            return Ok::<_, io::Error>(None);
        }
        let mut bytes = vec![0_u8; left.min(64 * 1024) as usize];
        file.read_exact(&mut bytes).await?;
        let remaining = left - bytes.len() as u64;
        Ok(Some((bytes, (file, remaining, permit))))
    });
    Body::from_stream(stream)
}

async fn upload(State(state): State<Arc<ReadState>>, headers: HeaderMap, body: Body) -> Response {
    if !state.session.writes_ready() {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    }
    let Some(policy) = state.session.current() else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let upload = state
        .storage
        .upload_fallback(&state.http, &state.credentials, headers, body);
    no_store(
        state
            .session
            .guard(&policy, upload)
            .await
            .unwrap_or(StatusCode::CONFLICT),
    )
}

async fn upload_download(
    State(state): State<Arc<ReadState>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !state.session.writes_ready() {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    }
    let Some(policy) = state.session.current() else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let upload = state
        .storage
        .upload_download(&state.http, &state.credentials, headers, body);
    no_store(
        state
            .session
            .guard(&policy, upload)
            .await
            .unwrap_or(StatusCode::CONFLICT),
    )
}

async fn upload_lyrics(
    State(state): State<Arc<ReadState>>,
    headers: HeaderMap,
    body: Body,
) -> Response {
    if !state.session.writes_ready() {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    }
    let Some(policy) = state.session.current() else {
        return no_store(StatusCode::SERVICE_UNAVAILABLE);
    };
    let upload = state
        .storage
        .upload_lyrics(&state.http, &state.credentials, headers, body);
    no_store(
        state
            .session
            .guard(&policy, upload)
            .await
            .unwrap_or(StatusCode::CONFLICT),
    )
}

impl Storage {
    pub async fn serve(self, address: SocketAddr) -> Result<()> {
        if !address.ip().is_loopback() {
            return Err("Storage must listen on loopback behind a trusted HTTPS tunnel".into());
        }
        let credentials = Arc::new(self.read_credentials()?);
        let storage = Arc::new(self);
        let session = Arc::new(Session::default());
        let http = client()?;
        let state = Arc::new(ReadState {
            storage: storage.clone(),
            credentials: credentials.clone(),
            http: http.clone(),
            session: session.clone(),
        });
        let app = Router::new()
            .route("/v1/objects/{kind}/{digest}", get(read).head(read))
            .route("/v1/objects/audio/fallback", put(upload))
            .route("/v1/objects/audio/download", put(upload_download))
            .route("/v1/objects/artwork/fallback", put(upload))
            .route(
                "/v1/objects/artwork/override",
                put(artwork_override::upload),
            )
            .route(
                "/v1/objects/artwork/background",
                put(artwork_override::upload),
            )
            .route("/v1/objects/lyrics/fallback", put(upload_lyrics))
            .with_state(state);
        let listener = tokio::net::TcpListener::bind(address).await?;
        println!("Storage listening on {}", listener.local_addr()?);
        tokio::select! {
            result = storage.run_session(session, credentials, http) => result,
            result = axum::serve(listener, app) => Ok(result?),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn range_is_single_bounded_and_supports_suffixes() {
        assert_eq!(range("bytes=0-2", 10), Some((0, 2)));
        assert_eq!(range("bytes=5-", 10), Some((5, 9)));
        assert_eq!(range("bytes=-3", 10), Some((7, 9)));
        assert_eq!(range("bytes=0-100", 10), Some((0, 9)));
        for value in [
            "bytes=10-",
            "bytes=-0",
            "bytes=9-3",
            "bytes=0-2,4-5",
            "bytes=+1-2",
            "items=1-2",
        ] {
            assert_eq!(range(value, 10), None);
        }
    }
}

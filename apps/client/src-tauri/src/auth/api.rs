use std::time::Duration;

use reqwest::{redirect::Policy, Client, RequestBuilder, Response, StatusCode, Url};
use serde::{de::DeserializeOwned, Deserialize};
use url::Host;
use zeroize::Zeroizing;

use super::{AuthClient, AuthError, Session};

const RESPONSE_LIMIT: usize = 16 * 1024;

pub(crate) fn client() -> Result<Client, reqwest::Error> {
    Client::builder()
        .no_proxy()
        .redirect(Policy::none())
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(10))
        .build()
}

pub(crate) fn server_url(raw: &str) -> Result<Url, AuthError> {
    let input = raw.trim();
    if input.len() > 2048 || input.contains('\\') || input.chars().any(char::is_control) {
        return Err(AuthError::InvalidServerUrl);
    }
    let mut url = Url::parse(input).map_err(|_| AuthError::InvalidServerUrl)?;
    let loopback = match url.host() {
        Some(Host::Ipv4(ip)) => ip.is_loopback(),
        Some(Host::Ipv6(ip)) => ip.is_loopback(),
        Some(Host::Domain(_)) => false,
        None => return Err(AuthError::InvalidServerUrl),
    };
    if !(url.scheme() == "https" || url.scheme() == "http" && loopback)
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        return Err(AuthError::InvalidServerUrl);
    }
    if !url.path().ends_with('/') {
        url.path_segments_mut()
            .map_err(|_| AuthError::InvalidServerUrl)?
            .push("");
    }
    Ok(url)
}

pub(crate) fn endpoint(base: &Url, path: &str) -> Result<Url, AuthError> {
    base.join(path).map_err(|_| AuthError::InvalidServerUrl)
}

pub(crate) fn valid_token(token: &str) -> bool {
    token.len() == 43
        && token
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
}

pub(crate) async fn send_json<T: DeserializeOwned>(
    request: RequestBuilder,
) -> Result<T, AuthError> {
    send_json_bounded(request, RESPONSE_LIMIT).await
}

pub(crate) async fn send_json_bounded<T: DeserializeOwned>(
    request: RequestBuilder,
    limit: usize,
) -> Result<T, AuthError> {
    send_json_with_retry_after(request, limit)
        .await
        .map_err(AuthError::without_retry_after)
}

pub(crate) async fn send_json_with_retry_after<T: DeserializeOwned>(
    request: RequestBuilder,
    limit: usize,
) -> Result<T, AuthError> {
    let response = send(request).await?;
    let body = bounded_body(response, limit).await?;
    serde_json::from_slice(&body).map_err(|_| AuthError::UnexpectedResponse)
}

pub(crate) struct ReadProfile {
    pub(crate) origin: Url,
    user: uuid::Uuid,
    device: uuid::Uuid,
    pub(crate) access: Zeroizing<String>,
}

impl ReadProfile {
    pub(crate) fn new(session: &Session) -> Self {
        Self {
            origin: session.origin.clone(),
            user: session.user.id,
            device: session.device,
            access: session.access.clone(),
        }
    }

    pub(crate) fn matches(&self, session: &Session) -> bool {
        self.origin == session.origin
            && self.user == session.user.id
            && self.device == session.device
    }

    pub(crate) async fn refresh(&mut self, state: &AuthClient) -> Result<(), AuthError> {
        let mut current = state.session.lock().await;
        let session = current
            .as_mut()
            .filter(|session| self.matches(session))
            .ok_or(AuthError::AuthSessionExpired)?;
        if session.access == self.access {
            session.rotate(&state.http, &state.data_root).await?;
        }
        self.access = session.access.clone();
        Ok(())
    }

    pub(crate) async fn request<T: DeserializeOwned>(
        &mut self,
        state: &AuthClient,
        path: &str,
        limit: usize,
        make_request: impl Fn(Url) -> RequestBuilder,
    ) -> Result<T, AuthError> {
        self.request_sync(state, path, limit, make_request)
            .await
            .map_err(AuthError::without_retry_after)
    }

    pub(crate) async fn request_sync<T: DeserializeOwned>(
        &mut self,
        state: &AuthClient,
        path: &str,
        limit: usize,
        make_request: impl Fn(Url) -> RequestBuilder,
    ) -> Result<T, AuthError> {
        let ticket = state.collection_reads.start(None)?;
        self.request_sync_read(state, path, limit, make_request, &ticket)
            .await
    }

    pub(crate) async fn request_collection<T: DeserializeOwned>(
        &mut self,
        state: &AuthClient,
        path: &str,
        limit: usize,
        make_request: impl Fn(Url) -> RequestBuilder,
        ticket: &super::collection_reads::ReadTicket<'_>,
    ) -> Result<T, AuthError> {
        self.request_sync_read(state, path, limit, make_request, ticket)
            .await
            .map_err(AuthError::without_retry_after)
    }

    pub(crate) async fn request_sync_read<T: DeserializeOwned>(
        &mut self,
        state: &AuthClient,
        path: &str,
        limit: usize,
        make_request: impl Fn(Url) -> RequestBuilder,
        ticket: &super::collection_reads::ReadTicket<'_>,
    ) -> Result<T, AuthError> {
        let url = endpoint(&self.origin, path)?;
        let result = ticket
            .http(send_json_with_retry_after(
                make_request(url.clone()).bearer_auth(self.access.as_str()),
                limit,
            ))
            .await;
        let result = if matches!(&result, Err(AuthError::AuthSessionExpired)) {
            ticket.check()?;
            self.refresh(state).await?;
            ticket
                .http(send_json_with_retry_after(
                    make_request(url).bearer_auth(self.access.as_str()),
                    limit,
                ))
                .await
        } else {
            result
        };
        let mut current = state.session.lock().await;
        let session = current
            .as_mut()
            .filter(|session| self.matches(session))
            .ok_or(AuthError::AuthSessionExpired)?;
        ticket.check()?;
        self.finish(session, state, result)
    }

    pub(crate) fn finish<T>(
        &self,
        session: &mut Session,
        state: &AuthClient,
        result: Result<T, AuthError>,
    ) -> Result<T, AuthError> {
        // A concurrent request can rotate the access token after this request
        // was sent. An expired response to the old token must not revoke the
        // newly issued session. Explicit account/device revocations still win.
        if matches!(&result, Err(AuthError::AuthSessionExpired))
            && session.access != self.access
            && !session.access.is_empty()
        {
            return Err(AuthError::ServiceUnavailable);
        }
        session.handle_auth_result(&state.data_root, result)
    }
}

impl Session {
    pub(crate) async fn request_json<T: DeserializeOwned>(
        &mut self,
        state: &AuthClient,
        path: &str,
        limit: usize,
        make_request: impl Fn(Url) -> RequestBuilder,
    ) -> Result<T, AuthError> {
        self.request_sync_json(state, path, limit, make_request)
            .await
            .map_err(AuthError::without_retry_after)
    }

    pub(crate) async fn request_sync_json<T: DeserializeOwned>(
        &mut self,
        state: &AuthClient,
        path: &str,
        limit: usize,
        make_request: impl Fn(Url) -> RequestBuilder,
    ) -> Result<T, AuthError> {
        let url = endpoint(&self.origin, path)?;
        let initial = make_request(url.clone()).bearer_auth(self.access.as_str());
        let result = match send_json_with_retry_after(initial, limit).await {
            Err(AuthError::AuthSessionExpired) => {
                match self.rotate(&state.http, &state.data_root).await {
                    Ok(()) => {
                        let retry = make_request(url).bearer_auth(self.access.as_str());
                        send_json_with_retry_after(retry, limit).await
                    }
                    Err(error) => Err(error),
                }
            }
            result => result,
        };
        #[cfg(windows)]
        state.note_transport(&result);
        self.handle_auth_result(&state.data_root, result)
    }
}

pub(crate) async fn send_empty(request: RequestBuilder) -> Result<(), AuthError> {
    let response = send(request)
        .await
        .map_err(AuthError::without_retry_after)?;
    (response.status() == StatusCode::NO_CONTENT)
        .then_some(())
        .ok_or(AuthError::UnexpectedResponse)
}

async fn send(request: RequestBuilder) -> Result<Response, AuthError> {
    let response = request
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| AuthError::ServerUnreachable)?;
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    if let Some(error) = retry_after(status, response.headers()) {
        return Err(error);
    }
    #[derive(Deserialize)]
    struct ErrorBody {
        code: String,
    }
    let code = bounded_body(response, RESPONSE_LIMIT)
        .await
        .ok()
        .and_then(|bytes| serde_json::from_slice::<ErrorBody>(&bytes).ok())
        .map(|body| body.code);
    Err(map_http_error(status, code.as_deref()))
}

fn map_http_error(status: StatusCode, code: Option<&str>) -> AuthError {
    match (status, code) {
        (StatusCode::BAD_REQUEST, _) => AuthError::ValidationFailed,
        (StatusCode::UNAUTHORIZED, Some("AUTH_INVALID_CREDENTIALS")) => {
            AuthError::AuthInvalidCredentials
        }
        (StatusCode::UNAUTHORIZED, Some("AUTH_SESSION_EXPIRED")) => AuthError::AuthSessionExpired,
        (StatusCode::UNAUTHORIZED, Some("AUTH_REAUTH_REQUIRED")) => AuthError::AuthReauthRequired,
        (StatusCode::UNAUTHORIZED, Some("ACCOUNT_BLOCKED")) => AuthError::AccountBlocked,
        (StatusCode::UNAUTHORIZED, Some("DEVICE_REVOKED")) => AuthError::DeviceRevoked,
        (StatusCode::UNAUTHORIZED, Some("AUTH_SESSION_REVOKED")) => AuthError::AuthSessionRevoked,
        (StatusCode::UNAUTHORIZED, Some("ACCOUNT_DELETED")) => AuthError::AccountDeleted,
        (StatusCode::FORBIDDEN, _) => AuthError::AuthForbidden,
        (StatusCode::NOT_FOUND, Some("DEVICE_NOT_FOUND")) => AuthError::DeviceNotFound,
        (StatusCode::NOT_FOUND, Some("PLAYLIST_NOT_FOUND")) => AuthError::PlaylistNotFound,
        (StatusCode::NOT_FOUND, Some("ARTIST_NOT_FOUND")) => AuthError::ArtistNotFound,
        (StatusCode::NOT_FOUND, Some("TRACK_NOT_FOUND")) => AuthError::TrackNotFound,
        (StatusCode::NOT_FOUND, Some("IMPORT_PREVIEW_NOT_FOUND")) => {
            AuthError::ImportPreviewNotFound
        }
        (StatusCode::CONFLICT, Some("IMPORT_PREVIEW_EXPIRED")) => AuthError::ImportPreviewExpired,
        (StatusCode::CONFLICT, Some("IMPORT_ALREADY_APPLIED")) => AuthError::ImportAlreadyApplied,
        (StatusCode::CONFLICT, Some("IDEMPOTENCY_MISMATCH")) => AuthError::IdempotencyMismatch,
        (StatusCode::GONE, Some("CURSOR_EXPIRED")) => AuthError::CursorExpired,
        (StatusCode::CONFLICT, Some("AUTH_USERNAME_TAKEN")) => AuthError::AuthUsernameTaken,
        (StatusCode::CONFLICT, Some("PAIRING_UNAVAILABLE")) => AuthError::PairingUnavailable,
        (StatusCode::CONFLICT, Some("SYNC_CONFLICT")) => AuthError::SyncConflict,
        (StatusCode::CONFLICT, Some("SNAPSHOT_TOO_LARGE")) => AuthError::SnapshotTooLarge,
        (StatusCode::TOO_MANY_REQUESTS, _) => AuthError::RateLimitExceeded,
        (StatusCode::SERVICE_UNAVAILABLE, _) => AuthError::ServiceUnavailable,
        _ => AuthError::UnexpectedResponse,
    }
}

fn retry_after(status: StatusCode, headers: &reqwest::header::HeaderMap) -> Option<AuthError> {
    let code = match status {
        StatusCode::TOO_MANY_REQUESTS => "RATE_LIMIT_EXCEEDED",
        StatusCode::SERVICE_UNAVAILABLE => "SERVICE_UNAVAILABLE",
        _ => return None,
    };
    let retry_after_seconds = headers
        .get(reqwest::header::RETRY_AFTER)?
        .to_str()
        .ok()?
        .parse()
        .ok()?;
    Some(AuthError::RetryAfter {
        code,
        retry_after_seconds,
    })
}
pub(super) async fn bounded_body(
    mut response: Response,
    limit: usize,
) -> Result<Zeroizing<Vec<u8>>, AuthError> {
    if response
        .content_length()
        .is_some_and(|size| size > limit as u64)
    {
        return Err(AuthError::UnexpectedResponse);
    }
    let mut bytes = Zeroizing::new(Vec::new());
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| AuthError::ServerUnreachable)?
    {
        if chunk.len() > limit - bytes.len() {
            return Err(AuthError::UnexpectedResponse);
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sync_retry_after_keeps_the_delay_and_generic_errors_keep_their_code() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(reqwest::header::RETRY_AFTER, "120".parse().unwrap());
        let error = retry_after(StatusCode::TOO_MANY_REQUESTS, &headers).unwrap();
        assert_eq!(
            serde_json::to_value(error).unwrap(),
            serde_json::json!({"code":"RATE_LIMIT_EXCEEDED","retry_after_seconds":120})
        );
        assert_eq!(
            serde_json::to_value(error.without_retry_after()).unwrap(),
            "RATE_LIMIT_EXCEEDED"
        );
        assert_eq!(
            retry_after(StatusCode::SERVICE_UNAVAILABLE, &headers)
                .unwrap()
                .without_retry_after(),
            AuthError::ServiceUnavailable
        );
        assert!(retry_after(StatusCode::FORBIDDEN, &headers).is_none());
        headers.insert(reqwest::header::RETRY_AFTER, "-1".parse().unwrap());
        assert!(retry_after(StatusCode::TOO_MANY_REQUESTS, &headers).is_none());
    }

    #[test]
    fn allows_https_and_only_literal_loopback_for_http() {
        let base = server_url(" https://music.example.net/library ").unwrap();
        assert_eq!(
            endpoint(&base, "v1/me").unwrap().as_str(),
            "https://music.example.net/library/v1/me"
        );
        assert!(server_url("http://127.0.0.1:8787").is_ok());
        assert!(server_url("http://[::1]:8787").is_ok());
        for invalid in [
            "http://192.168.1.1",
            "http://localhost",
            "https://user:pass@example.com",
            "https://example.com?token=secret",
            "https://example.com#fragment",
            "file:///tmp/service",
        ] {
            assert_eq!(server_url(invalid), Err(AuthError::InvalidServerUrl));
        }
    }
}

#[cfg(test)]
mod import_error_tests {
    use super::*;

    #[test]
    fn precise_import_errors_reach_the_webview() {
        for (status, wire_code, expected) in [
            (
                StatusCode::NOT_FOUND,
                "IMPORT_PREVIEW_NOT_FOUND",
                AuthError::ImportPreviewNotFound,
            ),
            (
                StatusCode::CONFLICT,
                "IMPORT_PREVIEW_EXPIRED",
                AuthError::ImportPreviewExpired,
            ),
            (
                StatusCode::CONFLICT,
                "IMPORT_ALREADY_APPLIED",
                AuthError::ImportAlreadyApplied,
            ),
            (
                StatusCode::CONFLICT,
                "IDEMPOTENCY_MISMATCH",
                AuthError::IdempotencyMismatch,
            ),
            (
                StatusCode::NOT_FOUND,
                "TRACK_NOT_FOUND",
                AuthError::TrackNotFound,
            ),
        ] {
            let error = map_http_error(status, Some(wire_code));
            assert_eq!(error, expected);
            assert_eq!(
                serde_json::to_value(error).unwrap(),
                serde_json::json!(wire_code)
            );
        }
    }
}

use super::{api, endpoint, AuthError};
use reqwest::{Client, StatusCode, Url};
use serde::Deserialize;
use uuid::Uuid;

#[derive(Deserialize)]
pub(super) struct ServerInfo {
    pub(super) server_id: Uuid,
}

pub(super) async fn server_info(
    http: &Client,
    origin: &Url,
) -> Result<Option<ServerInfo>, AuthError> {
    let response = http
        .get(endpoint(origin, "v1/server/info")?)
        .header(reqwest::header::ACCEPT, "application/json")
        .send()
        .await
        .map_err(|_| AuthError::ServerUnreachable)?;
    if response.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    if !response.status().is_success() {
        return Err(if response.status().is_server_error() {
            AuthError::ServiceUnavailable
        } else {
            AuthError::UnexpectedResponse
        });
    }
    let bytes = api::bounded_body(response, 4096).await?;
    let info: ServerInfo =
        serde_json::from_slice(&bytes).map_err(|_| AuthError::UnexpectedResponse)?;
    if info.server_id.is_nil() {
        return Err(AuthError::UnexpectedResponse);
    }
    Ok(Some(info))
}

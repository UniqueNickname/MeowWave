//! In-process integration fixture only. For tests of desktop *features*, model
//! an operator provisioning the test desktop via the same server-local code
//! issuer as the CLI. Security/login tests use the unmodified production router.
use axum::{
    body::{to_bytes, Body},
    extract::{Request, State},
    http::{header, StatusCode},
    middleware::{self, Next},
    response::{IntoResponse, Response},
    Router,
};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use meowwave_server::auth::issue_desktop_enrollment;
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::SqlitePool;

pub(super) fn with_operator(router: Router, database: SqlitePool) -> Router {
    router.layer(middleware::from_fn_with_state(database, desktop_login))
}

async fn desktop_login(
    State(database): State<SqlitePool>,
    request: Request,
    next: Next,
) -> Response {
    if request.uri().path() != "/v1/auth/login" {
        return next.run(request).await;
    }
    let (mut parts, body) = request.into_parts();
    let Ok(bytes) = to_bytes(body, 8192).await else {
        return StatusCode::PAYLOAD_TOO_LARGE.into_response();
    };
    let Ok(mut input) = serde_json::from_slice::<Value>(&bytes) else {
        return next
            .run(Request::from_parts(parts, Body::from(bytes)))
            .await;
    };
    if input["device"]["platform"] != "windows" || input.get("desktop_proof").is_some() {
        return next
            .run(Request::from_parts(parts, Body::from(bytes)))
            .await;
    }
    let (Some(name), Some(device)) = (input["username"].as_str(), input["device"]["id"].as_str())
    else {
        return next
            .run(Request::from_parts(parts, Body::from(bytes)))
            .await;
    };
    // Deterministic proof only for the synthetic device, never production.
    let proof = URL_SAFE_NO_PAD.encode(Sha256::digest(
        format!("test desktop proof\0{device}").as_bytes(),
    ));
    let code = issue_desktop_enrollment(&database, name).await.ok();
    input["desktop_proof"] = Value::String(proof);
    if let Some(code) = code {
        input["desktop_enrollment"] = Value::String(code.to_string());
    }
    parts.headers.remove(header::CONTENT_LENGTH);
    next.run(Request::from_parts(parts, Body::from(input.to_string())))
        .await
}

//! OpenAI-compatible chat completions transport. The API key stays in this
//! module: it is never logged, cached or returned.
use std::{
    sync::OnceLock,
    time::{Duration, Instant},
};

use reqwest::{redirect::Policy, Client};
use serde::{de::DeserializeOwned, Deserialize};
use serde_json::{json, Value};

use super::Settings;

fn client() -> &'static Client {
    static CLIENT: OnceLock<Client> = OnceLock::new();
    CLIENT.get_or_init(|| {
        meowwave_native_music::http_builder()
            .redirect(Policy::none())
            .build()
            .expect("HTTP client")
    })
}

#[derive(Debug)]
pub(crate) enum AiError {
    Timeout,
    Transport(&'static str),
    Http(u16),
    Invalid,
}

impl AiError {
    pub(crate) fn reason(&self) -> String {
        match self {
            Self::Timeout => "timeout".into(),
            Self::Transport(value) => (*value).to_owned(),
            Self::Http(status) => format!("HTTP {status}"),
            Self::Invalid => "invalid response".into(),
        }
    }
}

fn transport_reason(error: &reqwest::Error) -> &'static str {
    if error.is_timeout() {
        "timeout"
    } else if error.is_connect() {
        "connection failed (DNS, TLS or network)"
    } else {
        "request failed"
    }
}

/// Some endpoints fence JSON inside a markdown block; accept both shapes.
fn unwrap_content(content: &str) -> &str {
    let content = content.trim();
    if let Some(rest) = content.strip_prefix("```") {
        let rest = rest.strip_prefix("json").unwrap_or(rest);
        return rest.trim_end_matches("```").trim();
    }
    content
}

pub(crate) async fn chat<T: DeserializeOwned>(
    settings: &Settings,
    task: &'static str,
    system: &str,
    user: Value,
    timeout: Duration,
) -> Result<T, AiError> {
    static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(2);
    let _slot = SLOTS
        .try_acquire()
        .map_err(|_| AiError::Transport("busy"))?;
    let model = settings
        .model
        .as_deref()
        .unwrap_or_default()
        .trim()
        .to_owned();
    let body = json!({
        "model": model,
        "messages": [
            { "role": "system", "content": system },
            { "role": "user", "content": user.to_string() },
        ],
        "temperature": 0,
        "response_format": { "type": "json_object" },
    });
    if crate::metadata::debug_enabled() {
        eprintln!("ai {task}: calling model={model}");
    }
    let started = Instant::now();
    let mut request = client()
        .post(settings.endpoint())
        .json(&body)
        .timeout(timeout);
    if let Some(key) = settings
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|key| !key.is_empty())
    {
        request = request.bearer_auth(key);
    }
    let decision = tokio::time::timeout(timeout, async {
        let mut response = request
            .send()
            .await
            .map_err(|error| AiError::Transport(transport_reason(&error)))?;
        if !response.status().is_success() {
            return Err(AiError::Http(response.status().as_u16()));
        }
        let mut body = Vec::new();
        while let Some(chunk) = response.chunk().await.map_err(|_| AiError::Invalid)? {
            if body.len() + chunk.len() > 65536 {
                return Err(AiError::Invalid);
            }
            body.extend_from_slice(&chunk);
        }
        let value: Value = serde_json::from_slice(&body).map_err(|_| AiError::Invalid)?;
        let content = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or(AiError::Invalid)?;
        // Structured-response validation: the verdict must deserialize exactly.
        serde_json::from_str(unwrap_content(content)).map_err(|_| AiError::Invalid)
    })
    .await;
    match decision {
        Ok(Ok(decision)) => {
            if crate::metadata::debug_enabled() {
                eprintln!("ai {task}: decided in {}ms", started.elapsed().as_millis());
            }
            Ok(decision)
        }
        Ok(Err(error)) => {
            if crate::metadata::debug_enabled() {
                eprintln!(
                    "ai {task}: {} in {}ms",
                    error.reason(),
                    started.elapsed().as_millis()
                );
            }
            Err(error)
        }
        Err(_) => {
            if crate::metadata::debug_enabled() {
                eprintln!("ai {task}: timeout after {}ms", timeout.as_millis());
            }
            Err(AiError::Timeout)
        }
    }
}

/// The connection check proves a real generation with a structured reply.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Ping {
    ok: bool,
}

pub(crate) async fn connection_check(
    settings: &Settings,
    timeout: Duration,
) -> Result<u128, AiError> {
    let started = Instant::now();
    let ping: Ping = chat(
        settings,
        "connection-check",
        "Reply with JSON only: {\"ok\": true}.",
        json!({ "ping": true }),
        timeout,
    )
    .await?;
    if !ping.ok {
        return Err(AiError::Invalid);
    }
    Ok(started.elapsed().as_millis())
}

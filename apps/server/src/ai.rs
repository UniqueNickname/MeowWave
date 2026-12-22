//! Optional metadata assistant. The catalog owns identity checks and writes.
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use sqlx::SqliteExecutor;

pub(crate) mod cache;
pub(crate) mod decisions;
pub(crate) mod import_choice;
pub(crate) mod openai;

mod secret;
pub(crate) use secret::seal_key;

const DAY: i64 = 86_400_000;
pub(super) const CACHE_TTL_MS: i64 = 7 * DAY;

/// Fallback endpoint for OpenAI-compatible cloud models.
pub(crate) const DEFAULT_BASE_URL: &str = "https://api.openai.com/v1";
/// Record matching runs inside the bounded maintenance worker.
pub(crate) const RECORD_TIMEOUT: Duration = Duration::from_secs(15);
/// Album and artist decisions stay inside the caller's discovery deadline.
pub(crate) const TASK_TIMEOUT: Duration = Duration::from_secs(4);
/// The connection check gives a slow local model time to load.
pub(crate) const CHECK_TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Clone, sqlx::FromRow)]
pub(crate) struct Settings {
    pub version: i64,
    pub enabled: bool,
    pub base_url: Option<String>,
    pub api_key: Option<String>,
    pub model: Option<String>,
}

impl Settings {
    pub(crate) async fn read<'e>(db: impl SqliteExecutor<'e>) -> Result<Settings, sqlx::Error> {
        sqlx::query_as("SELECT version,enabled,base_url,api_key,model FROM ai_settings WHERE id=1")
            .fetch_one(db)
            .await
    }

    pub(crate) async fn active(
        db: &sqlx::SqlitePool,
        cipher: &chacha20poly1305::XChaCha20Poly1305,
    ) -> Option<Self> {
        let settings = match Self::read(db).await {
            Ok(settings) => settings,
            Err(_) => {
                if crate::metadata::debug_enabled() {
                    eprintln!("ai settings: unavailable");
                }
                return None;
            }
        };
        if !settings.usable() {
            if crate::metadata::debug_enabled() {
                eprintln!(
                    "ai settings: {}",
                    if settings.enabled {
                        "model_missing"
                    } else {
                        "disabled"
                    }
                );
            }
            return None;
        }
        match settings.unlock(cipher) {
            Ok(config) => Some(config),
            Err(_) => {
                if crate::metadata::debug_enabled() {
                    eprintln!("ai settings: key_unavailable");
                }
                None
            }
        }
    }

    /// AI decides only when enabled and a model is selected.
    pub(crate) fn usable(&self) -> bool {
        self.enabled
            && self
                .model
                .as_deref()
                .is_some_and(|model| !model.trim().is_empty())
    }

    pub(crate) fn endpoint(&self) -> String {
        format!(
            "{}/chat/completions",
            self.base_url
                .as_deref()
                .unwrap_or(DEFAULT_BASE_URL)
                .trim()
                .trim_end_matches('/')
        )
    }

    pub(crate) fn masked_key(&self) -> Option<String> {
        mask(self.api_key.as_deref())
    }
}

/// The key is never logged or returned in full: only its last characters show.
pub(crate) fn mask(key: Option<&str>) -> Option<String> {
    let key = key?;
    if key.chars().count() <= 4 {
        return Some("••••".into());
    }
    let tail: String = key
        .chars()
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    Some(format!("••••{tail}"))
}

pub(crate) fn cache_key(settings: &Settings, task: &str, system: &str, request: &Value) -> String {
    let canonical = json!({ "model": settings.model, "endpoint":settings.endpoint(), "version":settings.version, "system":system, "task": task, "request": request });
    Sha256::digest(canonical.to_string().as_bytes())
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
pub(crate) static TEST_MODEL_GATE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

#[cfg(test)]
mod tests;

use serde::{Deserialize, Serialize};

use crate::auth::AuthFailure;

/// Admin chooses an OpenAI-compatible endpoint: local or cloud model. The
/// API key is optional (local models often ignore it) and never leaves the
/// server unmasked.
#[derive(Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub(in crate::admin) struct Config {
    pub(super) enabled: bool,
    pub(super) base_url: Option<String>,
    pub(super) api_key: Option<String>,
    pub(super) model: Option<String>,
}

impl Config {
    pub(super) fn defaults() -> Self {
        Self {
            enabled: false,
            base_url: None,
            api_key: None,
            model: None,
        }
    }

    pub(super) fn valid(&self) -> bool {
        (!self.enabled || self.model.as_deref().is_some_and(|m| !m.trim().is_empty()))
            && self.base_url.as_deref().is_none_or(|url| {
                (1..=2048).contains(&url.chars().count())
                    && reqwest::Url::parse(url).is_ok_and(|u| {
                        matches!(u.scheme(), "http" | "https")
                            && u.host().is_some()
                            && u.username().is_empty()
                            && u.password().is_none()
                            && u.query().is_none()
                            && u.fragment().is_none()
                    })
                    && !url.chars().any(|c| c.is_whitespace() || c.is_control())
            })
            && self.api_key.as_deref().is_none_or(|key| {
                (1..=512).contains(&key.chars().count())
                    && !key.chars().any(char::is_control)
                    && !key.chars().any(char::is_whitespace)
            })
            && self
                .model
                .as_deref()
                .is_none_or(|model| (1..=128).contains(&model.trim().chars().count()))
    }
}

#[derive(Deserialize, Serialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub(in crate::admin) enum Change {
    Save { version: i64, config: Config },
    Reset { version: i64 },
}

impl Change {
    pub(super) fn into_config(self) -> Result<(i64, Config, bool), AuthFailure> {
        let (version, config, reset) = match self {
            Self::Save { version, config } => (version, config, false),
            Self::Reset { version } => (version, Config::defaults(), true),
        };
        if !(1..9_007_199_254_740_991).contains(&version) || !config.valid() {
            return Err(AuthFailure::Validation);
        }
        Ok((version, config, reset))
    }
}

pub(super) fn keep_stored_key(
    config: Config,
    stored: super::Settings,
    cipher: &chacha20poly1305::XChaCha20Poly1305,
) -> Result<super::Settings, AuthFailure> {
    let mut next = super::Settings {
        version: stored.version,
        enabled: config.enabled,
        base_url: config.base_url,
        model: config.model,
        api_key: config.api_key,
    };
    if next
        .api_key
        .as_deref()
        .is_some_and(|key| key.starts_with('•'))
    {
        if next.endpoint() != stored.endpoint() {
            return Err(AuthFailure::Validation);
        }
        let stored = stored.unlock(cipher)?;
        if next.api_key != stored.masked_key() {
            return Err(AuthFailure::Validation);
        }
        next.api_key = stored.api_key;
    }
    Ok(next)
}

use serde::{Deserialize, Serialize};

use crate::auth::AuthFailure;

/// Admin chooses an OpenAI-compatible endpoint: local or cloud model. The
/// API key is optional (local models often ignore it) and never leaves the
/// server unmasked.
#[derive(Debug, Deserialize, Serialize, PartialEq)]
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
        self.base_url.as_deref().is_none_or(|url| {
            (1..=2048).contains(&url.chars().count())
                && (url.starts_with("http://") || url.starts_with("https://"))
                && !url.chars().any(|c| c.is_whitespace() || c.is_control())
        }) && self.api_key.as_deref().is_none_or(|key| {
            (1..=512).contains(&key.chars().count())
                && key != "••••"
                && !key.chars().any(char::is_whitespace)
        }) && self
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

/// A masked key is echoed back unchanged: the client shows it and sends the
/// stored value untouched.
pub(super) fn keep_stored_key(incoming: Option<String>, stored: Option<String>) -> Option<String> {
    match incoming {
        Some(key) if key.starts_with('•') => stored,
        incoming => incoming,
    }
}

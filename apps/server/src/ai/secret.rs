use super::Settings;
use crate::auth::{open_sealed, seal, AuthFailure};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;

// Separate authenticated context from pagination tokens and bind to destination.
fn context(settings: &Settings) -> String {
    format!("meowwave/ai-key/v1/{}", settings.endpoint())
}

pub(crate) fn seal_key(
    cipher: &XChaCha20Poly1305,
    settings: &Settings,
) -> Result<Option<String>, AuthFailure> {
    settings
        .api_key
        .as_ref()
        .map(|value| {
            let sealed = seal(
                cipher,
                &serde_json::json!(value),
                context(settings).as_bytes(),
            )?;
            Ok(format!("sealed:v1:{}", URL_SAFE_NO_PAD.encode(sealed)))
        })
        .transpose()
}

impl Settings {
    pub(crate) fn unlock(mut self, cipher: &XChaCha20Poly1305) -> Result<Self, AuthFailure> {
        // The initial draft stored plaintext. It is sealed on the next save.
        if let Some(value) = self
            .api_key
            .as_deref()
            .and_then(|k| k.strip_prefix("sealed:v1:"))
        {
            let bytes = URL_SAFE_NO_PAD
                .decode(value)
                .map_err(|_| AuthFailure::Unavailable)?;
            let decoded = open_sealed(cipher, &bytes, context(&self).as_bytes())?;
            self.api_key = Some(decoded.as_str().ok_or(AuthFailure::Unavailable)?.to_owned());
        }
        Ok(self)
    }
}

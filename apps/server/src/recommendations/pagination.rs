use crate::auth::{open_sealed, AuthFailure};
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::XChaCha20Poly1305;
use serde::Deserialize;

pub(crate) fn decode_cursor<T: for<'de> Deserialize<'de>>(
    cipher: &XChaCha20Poly1305,
    cursor: Option<&str>,
    context: &str,
) -> Result<Option<T>, AuthFailure> {
    let Some(cursor) = cursor else {
        return Ok(None);
    };
    if cursor.len() > 4096 {
        return Err(AuthFailure::Validation);
    }
    let bytes = URL_SAFE_NO_PAD
        .decode(cursor)
        .map_err(|_| AuthFailure::Validation)?;
    let value =
        open_sealed(cipher, &bytes, context.as_bytes()).map_err(|_| AuthFailure::Validation)?;
    serde_json::from_value(value)
        .map(Some)
        .map_err(|_| AuthFailure::Validation)
}

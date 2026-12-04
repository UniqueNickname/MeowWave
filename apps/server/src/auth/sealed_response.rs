use chacha20poly1305::{
    aead::{Aead, Payload},
    XChaCha20Poly1305, XNonce,
};
use zeroize::Zeroizing;

use super::login::AuthFailure;

pub(crate) fn seal(
    cipher: &XChaCha20Poly1305,
    body: &serde_json::Value,
    context: &[u8],
) -> Result<Vec<u8>, AuthFailure> {
    let bytes = Zeroizing::new(serde_json::to_vec(body).map_err(|_| AuthFailure::Unavailable)?);
    let mut nonce = [0; 24];
    getrandom::fill(&mut nonce).map_err(|_| AuthFailure::Unavailable)?;
    let ciphertext = cipher
        .encrypt(
            &XNonce::from(nonce),
            Payload {
                msg: &bytes,
                aad: context,
            },
        )
        .map_err(|_| AuthFailure::Unavailable)?;
    Ok([nonce.as_slice(), &ciphertext].concat())
}

pub(crate) fn open(
    cipher: &XChaCha20Poly1305,
    sealed: &[u8],
    context: &[u8],
) -> Result<serde_json::Value, AuthFailure> {
    let (nonce, ciphertext) = sealed
        .split_at_checked(24)
        .ok_or(AuthFailure::Unavailable)?;
    let nonce: [u8; 24] = nonce.try_into().map_err(|_| AuthFailure::Unavailable)?;
    let bytes = Zeroizing::new(
        cipher
            .decrypt(
                &XNonce::from(nonce),
                Payload {
                    msg: ciphertext,
                    aad: context,
                },
            )
            .map_err(|_| AuthFailure::Unavailable)?,
    );
    serde_json::from_slice(&bytes).map_err(|_| AuthFailure::Unavailable)
}

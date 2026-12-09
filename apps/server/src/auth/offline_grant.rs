use std::{
    fs::File,
    io::{self, ErrorKind, Read, Write},
    path::Path,
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use chacha20poly1305::{KeyInit, XChaCha20Poly1305};
use ed25519_dalek::{Signer, SigningKey};
use hkdf::Hkdf;
use serde_json::json;
use sha2::Sha256;
use tempfile::NamedTempFile;
use uuid::Uuid;
use zeroize::Zeroizing;

const OFFLINE_TTL_SECONDS: i64 = 30 * 24 * 60 * 60;

pub(super) struct OfflineGrant(SigningKey);

impl OfflineGrant {
    pub(super) fn receipt_cipher(&self, purpose: &[u8]) -> io::Result<XChaCha20Poly1305> {
        let mut key = Zeroizing::new([0; 32]);
        Hkdf::<Sha256>::new(None, self.0.as_bytes())
            .expand(purpose, &mut *key)
            .map_err(|_| io::Error::other("could not initialize receipt cipher"))?;
        XChaCha20Poly1305::new_from_slice(key.as_slice())
            .map_err(|_| io::Error::other("could not initialize receipt cipher"))
    }

    pub(super) fn open(path: &Path) -> io::Result<Self> {
        match Self::read(path) {
            Err(error) if error.kind() == ErrorKind::NotFound => Self::create(path),
            result => result,
        }
    }

    fn read(path: &Path) -> io::Result<Self> {
        let mut file = File::open(path)?;
        let mut seed = Zeroizing::new([0; 32]);
        file.read_exact(&mut *seed)?;
        if file.read(&mut [0])? != 0 {
            return Err(io::Error::new(
                ErrorKind::InvalidData,
                "invalid signing key length",
            ));
        }
        Ok(Self(SigningKey::from_bytes(&seed)))
    }

    fn create(path: &Path) -> io::Result<Self> {
        let parent = path
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        let mut seed = Zeroizing::new([0; 32]);
        getrandom::fill(&mut *seed)
            .map_err(|_| io::Error::other("system randomness unavailable"))?;
        let mut temporary = NamedTempFile::new_in(parent)?;
        temporary.write_all(&*seed)?;
        temporary.as_file().sync_all()?;
        match temporary.persist_noclobber(path) {
            Ok(_) => {
                #[cfg(unix)]
                File::open(parent)?.sync_all()?;
                Ok(Self(SigningKey::from_bytes(&seed)))
            }
            Err(error) if error.error.kind() == ErrorKind::AlreadyExists => Self::read(path),
            Err(error) => Err(error.error),
        }
    }

    pub(super) fn storage_public_key(&self) -> String {
        URL_SAFE_NO_PAD.encode(self.0.verifying_key().as_bytes())
    }

    pub(super) fn sign_storage(&self, payload: &[u8]) -> String {
        let message = format!("mw-storage-v1.{}", URL_SAFE_NO_PAD.encode(payload));
        let signature = self.0.sign(message.as_bytes());
        format!("{message}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }

    pub(super) fn verify_storage(&self, token: &str) -> Option<Vec<u8>> {
        if token.len() > 4096 {
            return None;
        }
        let (message, signature) = token.rsplit_once('.')?;
        let payload = message.strip_prefix("mw-storage-v1.")?;
        let signature = ed25519_dalek::Signature::from_slice(
            &URL_SAFE_NO_PAD.decode(signature).ok()?,
        )
        .ok()?;
        self.0
            .verifying_key()
            .verify_strict(message.as_bytes(), &signature)
            .ok()?;
        URL_SAFE_NO_PAD.decode(payload).ok()
    }

    pub(super) fn issue(&self, user: &str, device_id: Uuid, now_ms: i64, active: bool) -> String {
        let header = json!({
            "alg": "Ed25519",
            "typ": "meowwave-offline+jwt",
            "jwk": {
                "kty": "OKP",
                "crv": "Ed25519",
                "x": URL_SAFE_NO_PAD.encode(self.0.verifying_key().as_bytes()),
            },
        });
        let issued_at = now_ms / 1000;
        let claims = json!({
            "sub": user,
            "device_id": device_id,
            "iat": issued_at,
            "exp": issued_at + if active { OFFLINE_TTL_SECONDS } else { 0 },
        });
        let signed = format!(
            "{}.{}",
            URL_SAFE_NO_PAD.encode(header.to_string()),
            URL_SAFE_NO_PAD.encode(claims.to_string())
        );
        let signature = self.0.sign(signed.as_bytes());
        format!("{signed}.{}", URL_SAFE_NO_PAD.encode(signature.to_bytes()))
    }
}

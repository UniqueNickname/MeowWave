//! Termux CLI processes have no JVM for rustls-platform-verifier.
use reqwest::{Client, ClientBuilder};

/// Keep platform trust for desktop and Android app builds. The standalone
/// Android services use the CA bundle installed by Termux's package manager.
pub fn http_builder() -> ClientBuilder {
    let builder = Client::builder();
    #[cfg(target_os = "android")]
    if let Some(path) = std::env::var_os("MEOWWAVE_TERMUX_CA_BUNDLE") {
        return with_bundle(builder, &std::fs::read(path).unwrap_or_default());
    }
    builder
}

#[cfg(any(test, target_os = "android"))]
fn with_bundle(builder: ClientBuilder, pem: &[u8]) -> ClientBuilder {
    // Missing or malformed roots must never fall back to an uninitialized
    // Android verifier or disable certificate or hostname verification.
    builder.tls_certs_only(reqwest::Certificate::from_pem_bundle(pem).unwrap_or_default())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_termux_bundle_does_not_require_platform_verifier() {
        for data in [b"".as_slice(), b"broken"] {
            assert!(with_bundle(Client::builder(), data).build().is_ok());
        }
    }
}

//! Optional, compile-time OAuth credentials for an authorized native client.
use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const LOCAL: &str = "yandex-oauth.local";

fn credentials(text: &str) -> io::Result<(&str, &str)> {
    let mut lines = text.lines();
    let valid = |value: &str| {
        !value.is_empty()
            && value.len() <= 256
            && value
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_'))
    };
    match (lines.next(), lines.next(), lines.next()) {
        (Some(id), Some(secret), None) if valid(id) && valid(secret) => Ok((id, secret)),
        _ => Err(io::Error::other(
            "yandex-oauth.local must contain an authorized client ID and secret on two lines",
        )),
    }
}

fn generated(path: &Path) -> io::Result<String> {
    match fs::read_to_string(path) {
        Ok(text) => {
            let (id, secret) = credentials(&text)?;
            Ok(format!("Some(({id:?}, {secret:?}))"))
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok("None".into()),
        Err(error) => Err(error),
    }
}

pub fn generate() -> io::Result<()> {
    println!("cargo:rerun-if-changed={LOCAL}");
    let out = PathBuf::from(
        env::var_os("OUT_DIR").ok_or_else(|| io::Error::other("Cargo OUT_DIR is unavailable"))?,
    );
    fs::write(out.join("yandex-oauth.rs"), generated(Path::new(LOCAL))?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_local_credentials_without_echoing_them() {
        assert_eq!(
            credentials("fixture-id\r\nfixture-secret\r\n").unwrap(),
            ("fixture-id", "fixture-secret")
        );
        assert!(credentials("fixture-id\n").is_err());
        assert!(credentials("fixture-id\nfixture-secret\nextra").is_err());
        assert!(credentials("fixture-id\nsecret with spaces").is_err());
    }
}

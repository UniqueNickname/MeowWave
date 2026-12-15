//! Read local configuration before the async runtime starts. Explicit process
//! variables win; never print values, credentials, or the contents of .env.
use std::{env, io, path::Path};

const SERVER_KEYS: &[&str] = &[
    "MEOWWAVE_DB_PATH",
    "MEOWWAVE_BIND",
    "MEOWWAVE_DEEZER_ENABLED",
    "MEOWWAVE_METADATA_DEBUG",
    "MEOWWAVE_MUSICBRAINZ_CONTACT",
    "MEOWWAVE_SHARED_LYRICS_ENABLED",
    "MEOWWAVE_EMBEDDING_CPU_TIME_MS",
    "MEOWWAVE_EMBEDDING_MEMORY_BYTES",
    "MEOWWAVE_EMBEDDING_CONCURRENT_ANALYSES",
    "MEOWWAVE_EMBEDDING_ENQUEUE_RATE_PER_MINUTE",
];

fn entries(path: &Path) -> io::Result<Vec<(String, String)>> {
    if !path.try_exists()? {
        return Ok(Vec::new());
    }
    let input =
        dotenvy::from_path_iter(path).map_err(|_| io::Error::other("Could not read .env"))?;
    input
        .map(|entry| entry.map_err(|_| io::Error::other("Invalid .env syntax")))
        .filter(|entry| match entry {
            Ok((key, value)) => SERVER_KEYS.contains(&key.as_str()) && !value.is_empty(),
            Err(_) => true,
        })
        .collect()
}

pub(super) fn load() -> io::Result<()> {
    let path = Path::new(".env");
    let values = entries(path)?;
    for (key, value) in values {
        if env::var_os(&key).is_none() {
            env::set_var(key, value);
        }
    }
    if path.exists() {
        eprintln!("MeowWave: local .env read (explicit environment takes precedence)");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_only_server_settings_and_accepts_quoted_contact() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        std::fs::write(
            &path,
            "MEOWWAVE_MUSICBRAINZ_CONTACT=\"owner@example.invalid\"\nMEOWWAVE_DEEZER_ENABLED=true\nMEOWWAVE_SHARED_LYRICS_ENABLED=1\nMEOWWAVE_BIND=\nUNRELATED=private\n",
        )
        .unwrap();
        assert_eq!(
            entries(&path).unwrap(),
            vec![
                (
                    "MEOWWAVE_MUSICBRAINZ_CONTACT".into(),
                    "owner@example.invalid".into()
                ),
                ("MEOWWAVE_DEEZER_ENABLED".into(), "true".into()),
                ("MEOWWAVE_SHARED_LYRICS_ENABLED".into(), "1".into())
            ]
        );
    }
}

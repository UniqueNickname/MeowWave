//! Read local configuration before the async runtime starts. Explicit process
//! variables win; never print values, credentials, or the contents of .env.
use std::{
    env,
    fs::File,
    io::{self, BufRead, BufReader},
    path::Path,
};

const SERVER_KEYS: &[&str] = &[
    "MEOWWAVE_DB_PATH",
    "MEOWWAVE_BIND",
    "MEOWWAVE_CATALOG_PATH",
    "MEOWWAVE_CATALOG_SERVE_LOCAL",
    "MEOWWAVE_DAILY_MIX_SIZE",
    "MEOWWAVE_DAILY_MIX_FAMILIAR_PCT",
    "MEOWWAVE_THEMATIC_MAX_THEMES",
    "MEOWWAVE_THEMATIC_MAX_TRACKS",
    "MEOWWAVE_THEMATIC_MIN_TRACKS",
    "MEOWWAVE_THEMATIC_DIAGNOSTICS",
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
    // dotenvy's iterator does not remove a BOM (its environment-mutating load does).
    let mut reader =
        BufReader::new(File::open(path).map_err(|_| io::Error::other("Could not read .env"))?);
    if reader.fill_buf()?.starts_with(&[0xef, 0xbb, 0xbf]) {
        reader.consume(3);
    }
    let input = dotenvy::from_read_iter(reader);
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

    #[test]
    fn server_catalog_keys_support_windows_env_without_import_permission() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        std::fs::write(
            &path,
            "\u{feff}MEOWWAVE_CATALOG_PATH=\"D:/MeowWave Catalog\"\r\n\
             MEOWWAVE_CATALOG_SERVE_LOCAL=1 # intentional test setting\r\n\
             MEOWWAVE_EMBEAT_PATH=C:/fixture\r\n\
             MEOWWAVE_CATALOG_ALLOW_LOCAL_IMPORT=1\r\n",
        )
        .unwrap();
        assert_eq!(
            entries(&path).unwrap(),
            vec![
                ("MEOWWAVE_CATALOG_PATH".into(), "D:/MeowWave Catalog".into()),
                ("MEOWWAVE_CATALOG_SERVE_LOCAL".into(), "1".into()),
            ]
        );
    }

    #[test]
    fn accepts_quoted_windows_paths_generated_by_lyrics_setup() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(".env");
        std::fs::write(
            &path,
            "MEOWWAVE_LYRICS_ALIGNMENT_PYTHON=\"C:/Users/Test User/AppData/Local/MeowWave/lyrics-venv/Scripts/python.exe\"\r\n\
             MEOWWAVE_FFMPEG_PATH=\"C:/Program Files/FFmpeg/bin/ffmpeg.exe\"\r\n\
             MEOWWAVE_BIND=127.0.0.1:8787\r\n",
        )
        .unwrap();
        assert_eq!(
            entries(&path).unwrap(),
            vec![("MEOWWAVE_BIND".into(), "127.0.0.1:8787".into())]
        );
    }
}

use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::Path,
};

use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizer;
use reqwest::Url;
use tempfile::NamedTempFile;
use uuid::Uuid;

pub(super) fn installation_id(root: &Path) -> io::Result<Uuid> {
    fs::create_dir_all(root)?;
    let path = root.join("installation-id");
    match read_id(&path) {
        Err(error) if error.kind() == ErrorKind::NotFound => {
            let id = Uuid::new_v4();
            let mut file = NamedTempFile::new_in(root)?;
            file.write_all(id.as_bytes())?;
            file.as_file().sync_all()?;
            match file.persist_noclobber(&path) {
                Ok(_) => Ok(id),
                Err(error) if error.error.kind() == ErrorKind::AlreadyExists => read_id(&path),
                Err(error) => Err(error.error),
            }
        }
        result => result,
    }
}

fn read_id(path: &Path) -> io::Result<Uuid> {
    let mut file = File::open(path)?;
    let mut bytes = [0; 16];
    file.read_exact(&mut bytes)?;
    if file.read(&mut [0])? != 0 {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "invalid installation ID",
        ));
    }
    Ok(Uuid::from_bytes(bytes))
}

pub(super) fn account_device(installation: Uuid, origin: &Url, username: &str) -> Uuid {
    let normalizer = ComposingNormalizer::new_nfc();
    let original = normalizer.normalize(username);
    let folded = CaseMapper::new().fold_string(&original);
    let name = normalizer.normalize(&folded);
    Uuid::new_v5(&installation, format!("{origin}\0{name}").as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installation_survives_reopen_and_device_is_scoped_to_account_and_server() {
        let root = tempfile::tempdir().unwrap();
        let installation = installation_id(root.path()).unwrap();
        assert_eq!(installation_id(root.path()).unwrap(), installation);
        let server = Url::parse("https://music.example/").unwrap();
        let other_server = Url::parse("https://other.example/").unwrap();
        let first = account_device(installation, &server, "E\u{301}Straße");
        assert_eq!(first, account_device(installation, &server, "ÉSTRASSE"));
        assert_ne!(first, account_device(installation, &server, "guest"));
        assert_ne!(
            first,
            account_device(installation, &other_server, "ÉSTRASSE")
        );
    }
}

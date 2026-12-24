use std::{
    fs,
    io::{self, Read, Seek, Write},
    path::Path,
};

const PROBE: &[u8] = b"meowwave-storage-v1";

pub(super) fn verify_app_storage(root: &Path) -> io::Result<()> {
    fs::create_dir_all(root)?;
    let mut probe = tempfile::NamedTempFile::new_in(root)?;
    probe.write_all(PROBE)?;
    probe.as_file().sync_all()?;
    probe.rewind()?;
    let mut bytes = Vec::new();
    probe.read_to_end(&mut bytes)?;
    if bytes != PROBE {
        return Err(io::Error::other("app storage verification failed"));
    }
    probe.close()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifies_private_storage_without_leaving_probe_files() {
        let root = tempfile::tempdir().unwrap();
        let data = root.path().join("app-data");
        verify_app_storage(&data).unwrap();
        verify_app_storage(&data).unwrap();
        assert_eq!(fs::read_dir(data).unwrap().count(), 0);
    }

    #[test]
    fn fails_when_app_data_path_is_a_file() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("app-data");
        fs::write(&file, b"preserve").unwrap();
        assert!(verify_app_storage(&file).is_err());
        assert_eq!(fs::read(file).unwrap(), b"preserve");
    }
}

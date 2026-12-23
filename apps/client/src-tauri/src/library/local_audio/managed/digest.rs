use super::AudioError;
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::Read,
    os::windows::fs::MetadataExt,
};
pub(crate) fn digest(path: &std::path::Path) -> Result<(i64, Vec<u8>), AudioError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| AudioError::FileMissing)?;
    if !metadata.is_file()
        || metadata.file_attributes() & 0x400 != 0
        || metadata.len() == 0
        || i64::try_from(metadata.len()).is_err()
    {
        return Err(AudioError::AudioFormatUnsupported);
    }
    let mut input = File::open(path).map_err(|_| AudioError::FileMissing)?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 64 * 1024];
    let mut size = 0_u64;
    loop {
        let read = input
            .read(&mut buffer)
            .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
        if read == 0 {
            break;
        }
        size += read as u64;
        if size > metadata.len() {
            return Err(AudioError::AudioFormatUnsupported);
        }
        hash.update(&buffer[..read]);
    }
    if size != metadata.len() {
        return Err(AudioError::AudioFormatUnsupported);
    }
    Ok((size as i64, hash.finalize().to_vec()))
}

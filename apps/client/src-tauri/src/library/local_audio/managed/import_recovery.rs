//! A Windows file ID proves that a leftover placement is the app's exact
//! temporary asset, even if another file later occupies the same path.
use std::{
    io,
    os::windows::{
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
};

use sha2::{Digest, Sha256};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, FileIdInfo, GetFileInformationByHandleEx, SetFileInformationByHandle,
    DELETE, FILE_ATTRIBUTE_REPARSE_POINT, FILE_DISPOSITION_INFO, FILE_FLAG_OPEN_REPARSE_POINT,
    FILE_GENERIC_READ, FILE_ID_INFO, FILE_SHARE_READ,
};

use super::*;

const ERROR: AudioError = AudioError::AudioLinkStorageUnavailable;

fn identity(file: &File) -> io::Result<[u8; 24]> {
    let info = &mut FILE_ID_INFO::default();
    // SAFETY: the handle is borrowed from a live File and info matches the class.
    let checked = unsafe {
        GetFileInformationByHandleEx(
            file.as_raw_handle().cast(),
            FileIdInfo,
            std::ptr::from_mut(info).cast(),
            std::mem::size_of::<FILE_ID_INFO>() as u32,
        )
    };
    if checked == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut key = [0u8; 24];
    key[..8].copy_from_slice(&info.VolumeSerialNumber.to_le_bytes());
    key[8..].copy_from_slice(&info.FileId.Identifier);
    Ok(key)
}

fn delete_owned(path: &Path, key: &[u8], size: i64, digest: &[u8]) -> io::Result<()> {
    let mut file = match fs::OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let metadata = file.metadata()?;
    if !metadata.is_file()
        || metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
        || metadata.len() != size as u64
        || identity(&file)? != key
    {
        return Ok(());
    }
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    if hash.finalize().as_slice() != digest {
        return Ok(());
    }
    let discard = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: the file was opened with DELETE, and this API marks this exact
    // handle for removal. We never unlink a path that may have been replaced.
    let result = unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle().cast(),
            FileDispositionInfo,
            std::ptr::from_ref(&discard).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[derive(sqlx::FromRow)]
struct Placement {
    job_id: String,
    file_key: String,
    pending_path: String,
    pending_extension: String,
    pending_file_id: Vec<u8>,
    size_bytes: i64,
    sha256: Vec<u8>,
}

impl LocalAudioProfile<'_> {
    pub(super) async fn journal_import_placement(
        &mut self,
        asset: &ManagedAudio,
        origin: &LocalImportOrigin,
        temporary: &File,
    ) -> Result<(), AudioError> {
        let identity = identity(temporary).map_err(|_| ERROR)?;
        let saved = sqlx::query(
            "UPDATE local_audio_import_files SET pending_path=?,pending_extension=?,pending_file_id=?
             WHERE job_id=? AND file_key=? AND attempts=? AND state='committing'",
        )
        .bind(&asset.relative_path)
        .bind(&asset.extension)
        .bind(&identity[..])
        .bind(&origin.job_id)
        .bind(&origin.file_key)
        .bind(origin.attempt)
        .execute(&mut self.database)
        .await
        .map_err(|_| ERROR)?;
        if saved.rows_affected() != 1 {
            return Err(AudioError::DownloadCanceled);
        }
        Ok(())
    }

    pub(crate) async fn recover_import_placements(&mut self) -> Result<(), AudioError> {
        let pending: Vec<Placement> = sqlx::query_as(
            "SELECT f.job_id,f.file_key,f.pending_path,f.pending_extension,f.pending_file_id,f.size_bytes,f.sha256
             FROM local_audio_import_files f JOIN local_audio_import_jobs j ON j.id=f.job_id
             WHERE j.device_id=? AND f.pending_file_id IS NOT NULL LIMIT 128",
        )
        .bind(self.device.to_string())
        .fetch_all(&mut self.database)
        .await
        .map_err(|_| ERROR)?;
        if pending.is_empty() {
            return Ok(());
        }
        let root = self.managed_directory()?;
        for row in pending {
            let keep: bool = sqlx::query_scalar(
                "SELECT EXISTS(SELECT 1 FROM managed_audio WHERE relative_path=? COLLATE NOCASE)
                  OR EXISTS(SELECT 1 FROM local_audio_links)",
            )
            .bind(&row.pending_path)
            .fetch_one(&mut self.database)
            .await
            .map_err(|_| ERROR)?;
            if !keep {
                let path = asset_path(&root, &row.pending_extension, &row.pending_path)?;
                let key = row.pending_file_id;
                let digest = row.sha256;
                let size = row.size_bytes;
                tauri::async_runtime::spawn_blocking(move || {
                    delete_owned(&path, &key, size, &digest)
                })
                .await
                .map_err(|_| ERROR)?
                .map_err(|_| ERROR)?;
            }
            sqlx::query(
                "UPDATE local_audio_import_files SET pending_path=NULL,pending_extension=NULL,pending_file_id=NULL
                 WHERE job_id=? AND file_key=?",
            )
            .bind(row.job_id)
            .bind(row.file_key)
            .execute(&mut self.database)
            .await
            .map_err(|_| ERROR)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recovery_removes_only_the_exact_file_identity_and_digest() {
        let dir = tempfile::tempdir().unwrap();
        let track = dir.path().join("managed.wav");
        fs::write(&track, b"audio").unwrap();
        let file_id = identity(&File::open(&track).unwrap()).unwrap();
        let hash = Sha256::digest(b"audio");
        delete_owned(&track, &[0; 24], 5, &hash).unwrap();
        assert!(track.exists());
        delete_owned(&track, &file_id, 5, &Sha256::digest(b"wrong")).unwrap();
        assert!(track.exists());
        delete_owned(&track, &file_id, 5, &hash).unwrap();
        assert!(!track.exists());
    }
}

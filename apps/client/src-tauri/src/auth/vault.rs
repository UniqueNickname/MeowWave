use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read, Write},
    path::Path,
    ptr::{null, null_mut},
};

use tempfile::NamedTempFile;
use windows_sys::Win32::{
    Foundation::LocalFree,
    Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    },
};
use zeroize::{Zeroize, Zeroizing};

use super::{server_url, valid_token, AuthError, Session};

const FILE: &str = "session-v1.dpapi";
const INVALIDATED: &str = "session-v1.invalidated";
const LIMIT: usize = 16 * 1024;

pub(super) fn load(root: &Path) -> Result<Option<Session>, AuthError> {
    match fs::metadata(root.join(INVALIDATED)) {
        Ok(_) => return Ok(None),
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err(AuthError::SavedSessionUnreadable),
    }
    let file = match File::open(root.join(FILE)) {
        Ok(file) => file,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err(AuthError::SavedSessionUnreadable),
    };
    let mut encrypted = Vec::new();
    file.take(LIMIT as u64 + 1)
        .read_to_end(&mut encrypted)
        .map_err(|_| AuthError::SavedSessionUnreadable)?;
    let plaintext = crypt(&mut encrypted, false).map_err(|_| AuthError::SavedSessionUnreadable)?;
    let session: Session =
        serde_json::from_slice(&plaintext).map_err(|_| AuthError::SavedSessionUnreadable)?;
    if server_url(session.origin.as_str()).ok().as_ref() != Some(&session.origin)
        || !valid_token(&session.access)
        || !valid_token(&session.refresh)
    {
        return Err(AuthError::SavedSessionUnreadable);
    }
    Ok(Some(session))
}

pub(super) fn save(root: &Path, session: &Session) -> Result<(), AuthError> {
    let mut plaintext = Zeroizing::new(
        serde_json::to_vec(session).map_err(|_| AuthError::CredentialStorageUnavailable)?,
    );
    let encrypted =
        crypt(&mut plaintext, true).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    fs::create_dir_all(root).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    let mut file =
        NamedTempFile::new_in(root).map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.write_all(&encrypted)
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.as_file()
        .sync_all()
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    file.persist(root.join(FILE))
        .map_err(|_| AuthError::CredentialStorageUnavailable)?;
    Ok(())
}

pub(super) fn invalidate(root: &Path) -> Result<(), AuthError> {
    // Attempt both operations even if the first fails. A durable marker
    // blocks recovery of an old vault when deletion is interrupted.
    let marked = (|| {
        fs::create_dir_all(root)?;
        File::create(root.join(INVALIDATED))?.sync_all()
    })();
    let cleared = clear(root);
    if marked.is_err() && cleared.is_err() {
        return Err(AuthError::CredentialStorageUnavailable);
    }
    cleared
}

pub(super) fn allow_new_session(root: &Path) -> Result<(), AuthError> {
    match fs::remove_file(root.join(INVALIDATED)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AuthError::CredentialStorageUnavailable),
    }
}

pub(super) fn clear(root: &Path) -> Result<(), AuthError> {
    match fs::remove_file(root.join(FILE)) {
        Ok(()) => Ok(()),
        Err(error) if error.kind() == ErrorKind::NotFound => Ok(()),
        Err(_) => Err(AuthError::CredentialStorageUnavailable),
    }
}

pub(super) fn crypt(bytes: &mut [u8], protect: bool) -> io::Result<Zeroizing<Vec<u8>>> {
    if bytes.is_empty() || bytes.len() > LIMIT {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "invalid DPAPI input length",
        ));
    }
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_mut_ptr(),
    };
    let mut entropy = *b"MeowWave session v1";
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: entropy.len() as u32,
        pbData: entropy.as_mut_ptr(),
    };
    let mut output = Output(CRYPT_INTEGER_BLOB {
        cbData: 0,
        pbData: null_mut(),
    });
    // Both input buffers live for the call. Win32 allocates the output for LocalFree.
    let result = unsafe {
        if protect {
            CryptProtectData(
                &input,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output.0,
            )
        }
    };
    if result == 0 {
        return Err(io::Error::last_os_error());
    }
    if output.0.pbData.is_null() || output.0.cbData == 0 || output.0.cbData as usize > LIMIT {
        return Err(io::Error::new(
            ErrorKind::InvalidData,
            "invalid DPAPI output length",
        ));
    }
    // A successful DPAPI call owns an initialized allocation of cbData bytes.
    let data = unsafe { std::slice::from_raw_parts(output.0.pbData, output.0.cbData as usize) };
    Ok(Zeroizing::new(data.to_vec()))
}

struct Output(CRYPT_INTEGER_BLOB);

impl Drop for Output {
    fn drop(&mut self) {
        if !self.0.pbData.is_null() {
            // This allocation belongs to DPAPI, even when the caller rejects its length.
            unsafe {
                std::slice::from_raw_parts_mut(self.0.pbData, self.0.cbData as usize).zeroize();
                LocalFree(self.0.pbData.cast());
            }
        }
    }
}

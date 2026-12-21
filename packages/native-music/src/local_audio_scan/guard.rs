use super::Issue;
use std::{
    fs::{self, File, Metadata, OpenOptions},
    io,
    path::{Path, PathBuf},
};

pub(super) fn check(path: &Path) -> Result<Metadata, Issue> {
    let metadata = fs::symlink_metadata(path).map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            Issue::Missing
        } else {
            Issue::Unreadable
        }
    })?;
    if unsafe_type(&metadata) {
        return Err(Issue::UnsafePath);
    }
    Ok(metadata)
}

fn unsafe_type(metadata: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        use windows_sys::Win32::Storage::FileSystem::FILE_ATTRIBUTE_REPARSE_POINT;
        if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return true;
        }
    }
    metadata.file_type().is_symlink() || !(metadata.is_dir() || metadata.is_file())
}

pub(super) fn inside(path: &Path, root: &Path) -> Result<PathBuf, Issue> {
    let canonical = fs::canonicalize(path).map_err(|_| Issue::Unreadable)?;
    if !canonical.starts_with(root) {
        return Err(Issue::UnsafePath);
    }
    Ok(canonical)
}

pub(super) fn open(path: &Path, root: &Path) -> Result<File, Issue> {
    if !check(path)?.is_file() {
        return Err(Issue::UnsafePath);
    }
    let canonical = inside(path, root)?;
    let mut options = OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
        };
        options
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .share_mode(FILE_SHARE_READ);
    }
    let file = options.open(&canonical).map_err(|_| Issue::Unreadable)?;
    if unsafe_type(&file.metadata().map_err(|_| Issue::Unreadable)?) {
        return Err(Issue::UnsafePath);
    }
    #[cfg(windows)]
    {
        // Check the actual file handle, not just a path potentially changed
        // between canonicalization and open.
        if !opened_path(&file)?.starts_with(root) {
            return Err(Issue::UnsafePath);
        }
    }
    Ok(file)
}

#[cfg(windows)]
fn opened_path(file: &File) -> Result<PathBuf, Issue> {
    use std::{
        ffi::OsString,
        os::windows::{ffi::OsStringExt, io::AsRawHandle},
    };
    use windows_sys::Win32::Storage::FileSystem::GetFinalPathNameByHandleW;
    let mut buffer = vec![0u16; 32768];
    let count = unsafe {
        GetFinalPathNameByHandleW(
            file.as_raw_handle(),
            buffer.as_mut_ptr(),
            buffer.len() as u32,
            0,
        )
    } as usize;
    if count == 0 || count >= buffer.len() {
        return Err(Issue::UnsafePath);
    }
    Ok(OsString::from_wide(&buffer[..count]).into())
}

pub(super) struct Directory {
    pub(super) entries: fs::ReadDir,
    #[cfg(windows)]
    _handle: File,
}

pub(super) fn directory(path: &Path, root: &Path) -> Result<Directory, Issue> {
    let canonical = inside(path, root)?;
    #[cfg(windows)]
    let handle = {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_SHARE_READ,
            FILE_SHARE_WRITE,
        };
        // Hold the selected directory while iterating it, denying rename/delete.
        let handle = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT)
            .open(&canonical)
            .map_err(|_| Issue::Unreadable)?;
        let metadata = handle.metadata().map_err(|_| Issue::Unreadable)?;
        if !metadata.is_dir() || unsafe_type(&metadata) || !opened_path(&handle)?.starts_with(root)
        {
            return Err(Issue::UnsafePath);
        }
        handle
    };
    Ok(Directory {
        entries: fs::read_dir(canonical).map_err(|_| Issue::Unreadable)?,
        #[cfg(windows)]
        _handle: handle,
    })
}

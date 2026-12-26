//! Copy only regular files in the exact profile trees. Source data stays intact
//! until a verified location pointer has become authoritative.
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    os::windows::{
        ffi::OsStrExt,
        fs::{MetadataExt, OpenOptionsExt},
        io::AsRawHandle,
    },
    path::{Path, PathBuf},
};
use windows_sys::Win32::Storage::FileSystem::{
    FileDispositionInfo, SetFileInformationByHandle, DELETE, FILE_DISPOSITION_INFO,
    FILE_FLAG_OPEN_REPARSE_POINT, FILE_GENERIC_READ, FILE_SHARE_READ,
};

use super::super::{AudioError, ERROR};
use crate::library::local_audio::layout;

#[derive(Clone)]
pub(super) struct Entry {
    path: PathBuf,
    size: u64,
    hash: [u8; 32],
}

#[derive(Default)]
pub(super) struct Tree {
    pub(super) dirs: Vec<PathBuf>,
    files: Vec<Entry>,
}

fn open_regular(path: &Path) -> Result<File, AudioError> {
    layout::check_parents(path.parent().ok_or(ERROR)?)?;
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
        .map_err(|_| ERROR)?;
    let metadata = file.metadata().map_err(|_| ERROR)?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
        return Err(ERROR);
    }
    Ok(file)
}

fn fingerprint(path: &Path) -> Result<(u64, [u8; 32]), AudioError> {
    fingerprint_file(&mut open_regular(path)?)
}

fn fingerprint_file(file: &mut File) -> Result<(u64, [u8; 32]), AudioError> {
    let size = file.metadata().map_err(|_| ERROR)?.len();
    let mut hash = Sha256::new();
    let mut buf = [0; 64 * 1024];
    let mut total = 0u64;
    loop {
        let n = file.read(&mut buf).map_err(|_| ERROR)?;
        if n == 0 {
            break;
        }
        hash.update(&buf[..n]);
        total = total.checked_add(n as u64).ok_or(ERROR)?;
    }
    if total != size {
        return Err(ERROR);
    }
    Ok((size, hash.finalize().into()))
}

fn delete_verified(path: &Path, entry: &Entry) -> Result<(), AudioError> {
    layout::check_parents(path.parent().ok_or(ERROR)?)?;
    let mut file = match OpenOptions::new()
        .access_mode(FILE_GENERIC_READ | DELETE)
        .share_mode(FILE_SHARE_READ)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
        .open(path)
    {
        Ok(file) => file,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(_) => return Err(ERROR),
    };
    let metadata = file.metadata().map_err(|_| ERROR)?;
    if !metadata.is_file()
        || metadata.file_attributes() & 0x400 != 0
        || fingerprint_file(&mut file)? != (entry.size, entry.hash)
    {
        return Err(ERROR);
    }
    let discard = FILE_DISPOSITION_INFO { DeleteFile: true };
    // SAFETY: this live handle has DELETE access and points to the exact
    // regular file just verified. Never unlink the path after releasing it.
    if unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle().cast(),
            FileDispositionInfo,
            std::ptr::from_ref(&discard).cast(),
            std::mem::size_of::<FILE_DISPOSITION_INFO>() as u32,
        )
    } == 0
    {
        return Err(ERROR);
    }
    Ok(())
}

#[derive(Default)]
pub(super) struct Shape {
    pub(super) dirs: BTreeSet<PathBuf>,
    pub(super) files: BTreeSet<PathBuf>,
}

impl Shape {
    pub(super) fn include(
        &mut self,
        tree: &Tree,
        map: impl Fn(&Path) -> Option<PathBuf>,
    ) -> Result<(), AudioError> {
        for dir in tree.dirs.iter().filter_map(|path| map(path)) {
            if self.files.contains(&dir) || !self.dirs.insert(dir) {
                return Err(AudioError::DownloadDirectoryNotEmpty);
            }
        }
        for file in tree.files.iter().filter_map(|entry| map(&entry.path)) {
            if self.dirs.contains(&file) || !self.files.insert(file) {
                return Err(AudioError::DownloadDirectoryNotEmpty);
            }
        }
        Ok(())
    }

    pub(super) fn verify(&self, tree: &Tree) -> Result<(), AudioError> {
        if self.dirs.len() != tree.dirs.len()
            || self.files.len() != tree.files.len()
            || !tree.dirs.iter().all(|dir| self.dirs.contains(dir))
            || !tree
                .files
                .iter()
                .all(|entry| self.files.contains(&entry.path))
        {
            return Err(AudioError::DownloadDirectoryNotEmpty);
        }
        Ok(())
    }
}

fn visit(root: &Path, relative: &Path, tree: &mut Tree) -> Result<(), AudioError> {
    let path = root.join(relative);
    let meta = fs::symlink_metadata(&path).map_err(|_| ERROR)?;
    if meta.file_attributes() & 0x400 != 0 {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    if meta.is_dir() {
        tree.dirs.push(relative.to_owned());
        for entry in fs::read_dir(path).map_err(|_| ERROR)? {
            let entry = entry.map_err(|_| ERROR)?;
            visit(root, &relative.join(entry.file_name()), tree)?;
        }
    } else if meta.is_file() && !relative.as_os_str().is_empty() {
        let (size, hash) = fingerprint(&path)?;
        tree.files.push(Entry {
            path: relative.to_owned(),
            size,
            hash,
        });
    } else {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    Ok(())
}

pub(super) fn scan(root: &Path, optional: bool) -> Result<Tree, AudioError> {
    let mut tree = Tree::default();
    match fs::symlink_metadata(root) {
        Ok(meta) if meta.is_dir() && meta.file_attributes() & 0x400 == 0 => {}
        Err(e) if optional && e.kind() == std::io::ErrorKind::NotFound => return Ok(tree),
        _ => return Err(AudioError::DownloadDirectoryInvalid),
    }
    layout::check_parents(root)?;
    visit(root, Path::new(""), &mut tree)?;
    tree.dirs.sort();
    tree.files.sort_by(|a, b| a.path.cmp(&b.path));
    Ok(tree)
}

fn hash_path(hash: &mut Sha256, path: &Path) {
    let wide: Vec<_> = path.as_os_str().encode_wide().collect();
    hash.update((wide.len() as u64).to_le_bytes());
    for unit in wide {
        hash.update(unit.to_le_bytes());
    }
}

impl Tree {
    pub(super) fn digest(&self) -> String {
        let mut hash = Sha256::new();
        hash.update((self.dirs.len() as u64).to_le_bytes());
        for dir in &self.dirs {
            hash_path(&mut hash, dir);
        }
        hash.update((self.files.len() as u64).to_le_bytes());
        for file in &self.files {
            hash_path(&mut hash, &file.path);
            hash.update(file.size.to_le_bytes());
            hash.update(file.hash);
        }
        hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
    }

    pub(super) fn file_count(&self) -> usize {
        self.files.len()
    }

    pub(super) fn byte_count(&self) -> Result<u64, AudioError> {
        self.files.iter().try_fold(0_u64, |total, entry| {
            total.checked_add(entry.size).ok_or(ERROR)
        })
    }

    pub(super) fn copy(
        &self,
        source: &Path,
        target: &Path,
        partial: &Path,
        map: impl Fn(&Path) -> Option<PathBuf>,
        mut progress: impl FnMut(u64, bool),
    ) -> Result<(), AudioError> {
        for relative in &self.dirs {
            if let Some(mapped) = map(relative) {
                layout::ensure_directory(&target.join(mapped))?;
            }
        }
        for entry in &self.files {
            let Some(mapped) = map(&entry.path) else {
                progress(entry.size, true);
                continue;
            };
            let from = source.join(&entry.path);
            let to = target.join(mapped);
            if to == partial {
                return Err(AudioError::DownloadDirectoryInvalid);
            }
            let parent = to.parent().ok_or(ERROR)?;
            layout::check_parents(parent)?;
            // An interrupted staging copy may be reused only if that exact
            // file is already complete and identical to the captured source.
            match fs::symlink_metadata(&to) {
                Ok(_) if fingerprint(&to)? == (entry.size, entry.hash) => {
                    progress(entry.size, false)
                }
                Ok(_) => return Err(AudioError::DownloadDirectoryNotEmpty),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                    let mut input = open_regular(&from)?;
                    let mut output = OpenOptions::new()
                        .write(true)
                        .create_new(true)
                        .open(partial)
                        .map_err(|_| ERROR)?;
                    let mut hash = Sha256::new();
                    let mut buf = [0; 64 * 1024];
                    let mut bytes = 0u64;
                    loop {
                        let n = input.read(&mut buf).map_err(|_| ERROR)?;
                        if n == 0 {
                            break;
                        }
                        output.write_all(&buf[..n]).map_err(|_| ERROR)?;
                        hash.update(&buf[..n]);
                        bytes += n as u64;
                        progress(n as u64, false);
                    }
                    output.sync_all().map_err(|_| ERROR)?;
                    drop(output);
                    if bytes != entry.size
                        || <[u8; 32]>::from(hash.finalize()) != entry.hash
                        || fingerprint(partial)? != (entry.size, entry.hash)
                    {
                        return Err(ERROR);
                    }
                    if fs::symlink_metadata(&to).is_ok() {
                        return Err(AudioError::DownloadDirectoryNotEmpty);
                    }
                    fs::rename(partial, &to).map_err(|_| ERROR)?;
                }
                Err(_) => return Err(ERROR),
            }
            progress(0, true);
        }
        Ok(())
    }

    pub(super) fn cleanup(&self, source: &Path) -> bool {
        let mut pending = false;
        for entry in &self.files {
            let path = source.join(&entry.path);
            if delete_verified(&path, entry).is_err() {
                pending = true;
            }
        }
        for relative in self.dirs.iter().rev() {
            let path = source.join(relative);
            match fs::symlink_metadata(&path) {
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Ok(meta)
                    if meta.is_dir()
                        && meta.file_attributes() & 0x400 == 0
                        && layout::check_parents(&path).is_ok() =>
                {
                    if fs::remove_dir(path).is_err() {
                        pending = true;
                    }
                }
                _ => pending = true,
            }
        }
        pending
    }
}

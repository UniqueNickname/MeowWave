use std::{
    fs, io,
    path::{Path, PathBuf},
};
#[cfg(test)]
use std::{fs::File, io::Read};

use serde::Serialize;
#[cfg(test)]
use sha2::{Digest, Sha256};

#[cfg(test)]
use super::{empty_directory, MetadataExt};
use super::{AudioError, ERROR};

#[derive(Clone, Serialize)]
pub(crate) struct DirectoryProgress {
    phase: &'static str,
    files_done: usize,
    files_total: usize,
    bytes_done: u64,
    bytes_total: u64,
}

impl DirectoryProgress {
    pub(crate) fn phase(phase: &'static str) -> Self {
        Self {
            phase,
            files_done: 0,
            files_total: 0,
            bytes_done: 0,
            bytes_total: 0,
        }
    }

    pub(crate) fn copy(
        files_done: usize,
        files_total: usize,
        bytes_done: u64,
        bytes_total: u64,
    ) -> Self {
        Self {
            phase: "copying",
            files_done,
            files_total,
            bytes_done,
            bytes_total,
        }
    }
}

#[cfg(test)]
#[derive(Default)]
struct Manifest {
    directories: Vec<PathBuf>,
    files: Vec<(PathBuf, u64)>,
}

pub(crate) fn directory_key(path: &Path) -> Result<PathBuf, AudioError> {
    let canonical = match fs::canonicalize(path) {
        Ok(path) => path,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            let parent = path.parent().ok_or(ERROR)?;
            directory_key(parent)?.join(path.file_name().ok_or(ERROR)?)
        }
        Err(_) => return Err(ERROR),
    };
    Ok(PathBuf::from(canonical.to_string_lossy().to_lowercase()))
}

#[cfg(test)]
fn scan(root: &Path, relative: &Path, manifest: &mut Manifest) -> Result<(), AudioError> {
    let path = root.join(relative);
    let metadata = match fs::symlink_metadata(&path) {
        Ok(metadata) => metadata,
        Err(error)
            if relative.as_os_str().is_empty() && error.kind() == io::ErrorKind::NotFound =>
        {
            return Ok(());
        }
        Err(_) => return Err(ERROR),
    };
    if metadata.file_attributes() & 0x400 != 0 {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    if metadata.is_dir() {
        manifest.directories.push(relative.to_owned());
        for entry in fs::read_dir(path).map_err(|_| ERROR)? {
            let entry = entry.map_err(|_| ERROR)?;
            scan(root, &relative.join(entry.file_name()), manifest)?;
        }
    } else if metadata.is_file() && !relative.as_os_str().is_empty() {
        manifest.files.push((relative.to_owned(), metadata.len()));
    } else {
        return Err(AudioError::DownloadDirectoryInvalid);
    }
    Ok(())
}

#[cfg(test)]
fn fingerprint(path: &Path) -> Result<Vec<u8>, AudioError> {
    let metadata = fs::symlink_metadata(path).map_err(|_| ERROR)?;
    if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
        return Err(ERROR);
    }
    let mut file = File::open(path).map_err(|_| ERROR)?;
    let mut hash = Sha256::new();
    let mut buffer = [0; 64 * 1024];
    loop {
        let count = file.read(&mut buffer).map_err(|_| ERROR)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    Ok(hash.finalize().to_vec())
}

#[cfg(test)]
pub(super) struct PreparedMove {
    source: PathBuf,
    target: PathBuf,
    manifest: Manifest,
}

#[cfg(test)]
impl PreparedMove {
    // Remove only verified copies, never the whole selected base folder.
    pub(super) fn cleanup(self) -> bool {
        let mut pending = false;
        for (relative, _) in &self.manifest.files {
            let old = self.source.join(relative);
            let new = self.target.join(relative);
            let safe = super::super::layout::check_parents(old.parent().unwrap_or(&self.source))
                .is_ok()
                && super::super::layout::check_parents(new.parent().unwrap_or(&self.target))
                    .is_ok()
                && fingerprint(&old).is_ok_and(|hash| fingerprint(&new) == Ok(hash));
            if !safe || fs::remove_file(old).is_err() {
                pending = true;
            }
        }
        for relative in self.manifest.directories.iter().rev() {
            let path = self.source.join(relative);
            if super::super::layout::check_parents(&path).is_err() || fs::remove_dir(path).is_err()
            {
                pending = true;
            }
        }
        pending
    }
}

#[cfg(test)]
fn prepare_with(
    source: PathBuf,
    target: PathBuf,
    report: impl Fn(DirectoryProgress),
) -> Result<PreparedMove, AudioError> {
    let mut manifest = Manifest::default();
    scan(&source, Path::new(""), &mut manifest)?;
    let mut event = DirectoryProgress {
        phase: "copying",
        files_done: 0,
        files_total: manifest.files.len(),
        bytes_done: 0,
        bytes_total: manifest.files.iter().map(|(_, size)| size).sum(),
    };
    report(event.clone());

    if !empty_directory(&target) {
        // A previous interruption may have published the complete copy before
        // committing SQLite. Resume only if the whole tree is identical.
        let mut existing = Manifest::default();
        scan(&target, Path::new(""), &mut existing)?;
        let mut old_dirs = manifest.directories.clone();
        let mut new_dirs = existing.directories;
        old_dirs.sort();
        new_dirs.sort();
        let mut old_files = manifest.files.clone();
        let mut new_files = existing.files;
        old_files.sort();
        new_files.sort();
        if old_dirs != new_dirs || old_files != new_files {
            return Err(AudioError::DownloadDirectoryNotEmpty);
        }
        for (relative, size) in &manifest.files {
            if fingerprint(&source.join(relative))? != fingerprint(&target.join(relative))? {
                return Err(AudioError::DownloadDirectoryNotEmpty);
            }
            event.files_done += 1;
            event.bytes_done += size;
            report(event.clone());
        }
    } else {
        let parent = target.parent().ok_or(ERROR)?;
        let stage = tempfile::Builder::new()
            .prefix(".meowwave-move-")
            .tempdir_in(parent)
            .map_err(|_| ERROR)?;
        for relative in &manifest.directories {
            if !relative.as_os_str().is_empty() {
                fs::create_dir(stage.path().join(relative)).map_err(|_| ERROR)?;
            }
        }
        for (relative, size) in &manifest.files {
            let from = source.join(relative);
            let to = stage.path().join(relative);
            if fs::copy(&from, &to).map_err(|_| ERROR)? != *size
                || fingerprint(&from)? != fingerprint(&to)?
            {
                return Err(ERROR);
            }
            File::options()
                .write(true)
                .open(&to)
                .and_then(|file| file.sync_all())
                .map_err(|_| ERROR)?;
            event.files_done += 1;
            event.bytes_done += size;
            report(event.clone());
        }
        // Never overwrite an occupied destination, including a junction.
        if !empty_directory(&target) {
            return Err(AudioError::DownloadDirectoryNotEmpty);
        }
        if target.exists() {
            fs::remove_dir(&target).map_err(|_| ERROR)?;
        }
        fs::rename(stage.path(), &target).map_err(|_| ERROR)?;
    }
    event.phase = "finishing";
    report(event);
    Ok(PreparedMove {
        source,
        target,
        manifest,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_nested_audio_and_artwork_before_removing_source() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("old");
        let target = temp.path().join("new");
        fs::create_dir_all(source.join("Artist/Album")).unwrap();
        fs::write(source.join("Artist/Album/song.mp3"), b"song").unwrap();
        fs::write(source.join("Artist/Album/cover.webp"), b"cover").unwrap();
        let moved = prepare_with(source.clone(), target.clone(), |_| {}).unwrap();
        assert!(source.join("Artist/Album/song.mp3").exists());
        assert_eq!(
            fs::read(target.join("Artist/Album/song.mp3")).unwrap(),
            b"song"
        );
        assert_eq!(
            fs::read(target.join("Artist/Album/cover.webp")).unwrap(),
            b"cover"
        );
        assert!(!moved.cleanup());
        assert!(!source.exists());
    }

    #[test]
    fn refuses_conflicting_target_and_can_resume_identical_copy() {
        let temp = tempfile::tempdir().unwrap();
        let source = temp.path().join("old");
        let target = temp.path().join("new");
        fs::create_dir(&source).unwrap();
        fs::create_dir(&target).unwrap();
        fs::write(source.join("song.mp3"), b"song").unwrap();
        fs::write(target.join("song.mp3"), b"else").unwrap();
        assert!(matches!(
            prepare_with(source.clone(), target.clone(), |_| {}),
            Err(AudioError::DownloadDirectoryNotEmpty)
        ));
        assert_eq!(fs::read(target.join("song.mp3")).unwrap(), b"else");
        assert_eq!(fs::read(source.join("song.mp3")).unwrap(), b"song");
        fs::write(target.join("song.mp3"), b"song").unwrap();
        let moved = prepare_with(source.clone(), target, |_| {}).unwrap();
        assert!(!moved.cleanup());
        assert!(!source.exists());
    }
}

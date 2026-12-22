//! Reopen only within the original scan root and copy the verified bytes.
use std::{
    io::{Read, Write},
    path::Path,
};

use sha2::{Digest, Sha256};

use super::{guard, Issue, MAX_AUDIO_SIZE};

/// The caller supplies an app-owned, newly created staging file. The source
/// handle is read-only and excludes writers on Windows. Nothing is published
/// by this function, even if interrupted or if verification fails.
pub fn copy(
    source: &Path,
    root: &Path,
    size: u64,
    sha256: &[u8],
    output: &mut impl Write,
    canceled: impl Fn() -> bool,
) -> Result<(), Issue> {
    if !(1..=MAX_AUDIO_SIZE).contains(&size) || sha256.len() != 32 {
        return Err(Issue::InvalidAudio);
    }
    let mut input = guard::open(source, root)?;
    let before = input.metadata().map_err(|_| Issue::Unreadable)?;
    if before.len() != size {
        return Err(Issue::Changed);
    }
    let mut hash = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    let mut remaining = size;
    while remaining != 0 {
        if canceled() {
            return Err(Issue::Changed);
        }
        let count = remaining.min(buffer.len() as u64) as usize;
        input
            .read_exact(&mut buffer[..count])
            .map_err(|_| Issue::Changed)?;
        hash.update(&buffer[..count]);
        output
            .write_all(&buffer[..count])
            .map_err(|_| Issue::Unreadable)?;
        remaining -= count as u64;
    }
    let after = input.metadata().map_err(|_| Issue::Unreadable)?;
    if before.modified().ok() != after.modified().ok()
        || after.len() != size
        || hash.finalize().as_slice() != sha256
    {
        return Err(Issue::Changed);
    }
    output.flush().map_err(|_| Issue::Unreadable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copy_checks_digest_even_for_exact_size_and_does_not_mutate_source() {
        let root = tempfile::tempdir().unwrap();
        let root = std::fs::canonicalize(root.path()).unwrap();
        let path = root.join("track.wav");
        std::fs::write(&path, b"old").unwrap();
        let mut output = Vec::new();
        assert_eq!(
            copy(
                &path,
                &root,
                3,
                &Sha256::digest(b"old"),
                &mut output,
                || false
            ),
            Ok(())
        );
        assert_eq!(output, b"old");
        std::fs::write(&path, b"new").unwrap();
        output.clear();
        assert_eq!(
            copy(
                &path,
                &root,
                3,
                &Sha256::digest(b"old"),
                &mut output,
                || false
            ),
            Err(Issue::Changed)
        );
        assert_eq!(std::fs::read(path).unwrap(), b"new");
    }
}

//! A profile-private receipt for an interrupted permanent Storage transfer.
//! The grant is never persisted: only recording identity and verified byte facts.
use super::{digest_bytes, AudioProvenance, Delivery, ProfileScope, Uuid};
use crate::library::local_audio::{layout, managed::digest};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io::{Read, Write},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
};

const RECEIPT_LIMIT: u64 = 32 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Receipt {
    pub(crate) device: Uuid,
    pub(crate) operation_id: Option<String>,
    pub(crate) requested: Uuid,
    pub(crate) recording: Uuid,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) object_key: String,
    pub(crate) size_bytes: u64,
    pub(crate) mime_type: String,
    pub(crate) expected_ms: u64,
    pub(crate) provenance: AudioProvenance,
}

pub(super) fn extension(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "audio/mp4" => "m4a",
        "audio/flac" => "flac",
        "audio/mpeg" => "mp3",
        "audio/wav" => "wav",
        "audio/aac" => "aac",
        "audio/ogg" => "ogg",
        _ => return None,
    })
}

pub(crate) fn root(scope: &ProfileScope) -> Option<PathBuf> {
    Some(
        scope
            .path
            .parent()?
            .join("storage-transfer-recovery")
            .join(scope.device.to_string()),
    )
}

pub(crate) fn stage(scope: &ProfileScope, receipt: &Receipt) -> Option<tempfile::TempDir> {
    let root = root(scope)?;
    layout::ensure_directory(&root).ok()?;
    let directory = tempfile::Builder::new()
        .prefix("transfer-")
        .tempdir_in(root)
        .ok()?;
    let json = serde_json::to_vec(receipt).ok()?;
    if json.len() as u64 > RECEIPT_LIMIT {
        return None;
    }
    let mut file = File::create(directory.path().join("receipt.json")).ok()?;
    file.write_all(&json).ok()?;
    file.sync_all().ok()?;
    Some(directory)
}

pub(crate) struct Staged {
    pub(crate) directory: PathBuf,
    pub(crate) path: PathBuf,
    pub(crate) receipt: Receipt,
}

fn regular(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.is_file() && m.file_attributes() & 0x400 == 0)
}

fn read(directory: &Path, device: Uuid) -> Option<Staged> {
    layout::check_parents(directory).ok()?;
    let receipt_path = directory.join("receipt.json");
    if !regular(&receipt_path) {
        return None;
    }
    let mut bytes = Vec::new();
    File::open(receipt_path)
        .ok()?
        .take(RECEIPT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    if bytes.len() as u64 > RECEIPT_LIMIT {
        return None;
    }
    let receipt: Receipt = serde_json::from_slice(&bytes).ok()?;
    if receipt.device != device
        || receipt
            .operation_id
            .as_deref()
            .is_some_and(|id| Uuid::parse_str(id).is_err())
        || receipt.provenance.downloaded_via != Delivery::Storage
        || !(1..=1_205_000).contains(&receipt.expected_ms)
        || receipt.size_bytes == 0
        || i64::try_from(receipt.size_bytes).is_err()
        || digest_bytes(&receipt.object_key).is_none()
    {
        return None;
    }
    // Only the filenames created by the native transfer are admissible.
    let expected = extension(&receipt.mime_type)?;
    let path = directory.join(format!("audio.{expected}"));
    if !regular(&path)
        || ["m4a", "flac", "mp3", "wav", "aac", "ogg"]
            .into_iter()
            .filter(|ext| *ext != expected)
            .any(|ext| directory.join(format!("audio.{ext}")).exists())
    {
        return None;
    }
    Some(Staged {
        directory: directory.to_owned(),
        path,
        receipt,
    })
}

pub(crate) fn retire(scope: &ProfileScope, directory: &Path) {
    if directory.parent() == root(scope).as_deref() {
        if let Some(item) = read(directory, scope.device) {
            item.discard();
        }
    }
}

pub(crate) fn list(scope: &ProfileScope) -> Vec<Staged> {
    let Some(root) = root(scope) else {
        return Vec::new();
    };
    if layout::check_parents(&root).is_err() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("transfer-"))
        .filter_map(|entry| read(&entry.path(), scope.device))
        .collect()
}

impl Staged {
    pub(crate) fn verified_digest(&self) -> Option<Vec<u8>> {
        let expected = digest_bytes(&self.receipt.object_key)?;
        let size = i64::try_from(self.receipt.size_bytes).ok()?;
        (digest(&self.path).ok()? == (size, expected.clone())).then_some(expected)
    }

    /// Retire known private files only, not arbitrary contents of a directory.
    pub(crate) fn discard(self) {
        if layout::check_parents(&self.directory).is_err() {
            return;
        }
        let receipt = self.directory.join("receipt.json");
        if regular(&self.path) && fs::remove_file(&self.path).is_err() {
            return;
        }
        if regular(&receipt) {
            let _ = fs::remove_file(receipt);
        }
        let _ = fs::remove_dir(self.directory);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::catalog::storage::tests::hex_digest;

    #[test]
    fn only_a_complete_exact_profile_transfer_is_recoverable() {
        let dir = tempfile::tempdir().unwrap();
        let scope = ProfileScope {
            path: dir.path().join("sync.sqlite"),
            device: Uuid::new_v4(),
        };
        let recording = Uuid::new_v4();
        let bytes = b"synthetic fixture";
        let receipt = Receipt {
            device: scope.device,
            operation_id: None,
            requested: recording,
            recording,
            title: "Test".into(),
            artist: None,
            object_key: hex_digest(bytes),
            size_bytes: bytes.len() as u64,
            mime_type: "audio/wav".into(),
            expected_ms: 1000,
            provenance: AudioProvenance::new(Delivery::Storage, None),
        };
        let stage = stage(&scope, &receipt).unwrap();
        let path = stage.path().join("audio.wav");
        fs::write(&path, &bytes[..4]).unwrap();
        // Keep simulates files left behind by a killed process.
        let directory = stage.keep();
        assert!(list(&scope)[0].verified_digest().is_none());
        fs::write(&path, bytes).unwrap();
        let item = list(&scope).pop().unwrap();
        assert!(item.verified_digest().is_some());
        let foreign = ProfileScope {
            path: scope.path.clone(),
            device: Uuid::new_v4(),
        };
        assert!(list(&foreign).is_empty());
        let mut wrong = bytes.to_vec();
        wrong[0] ^= 1;
        fs::write(&path, wrong).unwrap();
        assert!(item.verified_digest().is_none());
        item.discard();
        assert!(!directory.exists());
    }
}

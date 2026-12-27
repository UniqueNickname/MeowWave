use super::*;

impl LocalAudioProfile<'_> {
    pub(crate) async fn matching_audio(&mut self, size: i64, hash: &[u8]) -> Option<PathBuf> {
        let directory = self.managed_directory().ok()?;
        let rows: Vec<(String, String)> = sqlx::query_as(
            "SELECT extension, relative_path FROM managed_audio WHERE sha256=? AND size_bytes=?",
        )
        .bind(hash)
        .bind(size)
        .fetch_all(&mut self.database)
        .await
        .ok()?;
        for (extension, relative) in rows {
            let Ok(path) = asset_path(&directory, &extension, &relative) else {
                continue;
            };
            if fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == size as u64) {
                return Some(path);
            }
        }
        None
    }
}

// Never write through the link. Verify the linked bytes before publication.
pub(super) fn linked_part(
    owner: &Path,
    parent: &Path,
    size: i64,
    hash: &[u8],
) -> Option<tempfile::NamedTempFile> {
    let part = tempfile::Builder::new()
        .suffix(".part")
        .make_in(parent, |path| {
            fs::hard_link(owner, path)?;
            File::open(path).inspect_err(|_| {
                let _ = fs::remove_file(path);
            })
        })
        .ok()?;
    let (actual_size, actual_hash) = digest(part.path()).ok()?;
    (actual_size == size && actual_hash == hash).then_some(part)
}

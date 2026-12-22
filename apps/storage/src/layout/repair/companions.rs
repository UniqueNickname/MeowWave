//! Sidecars are bound to the audio stem and copied before the recorded audio
//! path changes. Only recognized, bounded lyric files are eligible.
use super::*;

#[derive(serde::Serialize, Deserialize)]
pub(super) struct Companion {
    pub(super) old_path: String,
    pub(super) new_path: String,
    pub(super) digest: String,
    pub(super) size: u64,
}

pub(super) fn adjacent(path: &Path) -> Result<Vec<PathBuf>> {
    let parent = path.parent().ok_or("invalid audio path")?;
    let stem = path
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or("invalid audio name")?;
    let prefix = format!("{stem}.").to_lowercase();
    let mut found = Vec::new();
    for entry in fs::read_dir(parent)? {
        let entry = entry?;
        if entry.path() != path
            && entry
                .file_name()
                .to_string_lossy()
                .to_lowercase()
                .starts_with(&prefix)
        {
            found.push(entry.path());
        }
    }
    found.sort();
    Ok(found)
}

fn recognized(suffix: &str) -> bool {
    if matches!(
        suffix,
        "lrc" | "txt" | "lyrics.json" | "lyrics.lrc" | "lyrics.txt"
    ) {
        return true;
    }
    let Some((id, extension)) = suffix
        .strip_prefix("meowwave-")
        .and_then(|s| s.split_once('.'))
    else {
        return false;
    };
    uuid::Uuid::parse_str(id).is_ok_and(|uuid| uuid.to_string() == id)
        && matches!(extension, "lyrics.json" | "lyrics.lrc" | "lyrics.txt")
}

impl Storage {
    pub(super) async fn plan_companions(
        &self,
        old: &Path,
        old_path: &str,
        new_path: &str,
    ) -> Result<Option<Vec<Companion>>> {
        let mut result = Vec::new();
        let stem = old
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid audio stem")?;
        let (old_parent, _) = old_path.rsplit_once('/').ok_or("missing audio directory")?;
        let (new_parent, new_filename) = new_path
            .rsplit_once('/')
            .ok_or("missing destination directory")?;
        let new_stem = Path::new(new_filename)
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("invalid destination name")?;
        let reserved: Vec<String> =
            sqlx::query_scalar("SELECT new_path FROM layout_repair_journal")
                .fetch_all(&self.database)
                .await?;
        let prefix = format!("{new_parent}/{new_stem}.").to_lowercase();
        if reserved
            .iter()
            .any(|path| path.to_lowercase().starts_with(&prefix))
            || !adjacent(&resolve(&self.root, new_path)?)?.is_empty()
        {
            return Ok(None);
        }
        for path in adjacent(old)? {
            let filename = path
                .file_name()
                .and_then(|s| s.to_str())
                .ok_or("invalid companion name")?;
            // Strip by stem character count, not byte count: case-insensitive
            // matching can vary UTF-8 widths across Unicode characters.
            let prefix: String = filename.chars().take(stem.chars().count() + 1).collect();
            let suffix: String = filename.chars().skip(stem.chars().count() + 1).collect();
            if prefix.to_lowercase() != format!("{stem}.").to_lowercase()
                || !recognized(&suffix.to_ascii_lowercase())
            {
                return Ok(None);
            }
            let metadata = safe_metadata(&path)?;
            if !metadata.is_file() || metadata.len() > 2 * 1024 * 1024 {
                return Ok(None);
            }
            let (digest, size) = crate::hash_file(&mut fs::File::open(&path)?)?;
            let destination = format!("{new_parent}/{new_stem}.{suffix}");
            if self.repair_destination_occupied(&destination).await?
                || result
                    .iter()
                    .any(|other: &Companion| other.new_path.eq_ignore_ascii_case(&destination))
            {
                return Ok(None);
            }
            result.push(Companion {
                old_path: format!("{old_parent}/{filename}"),
                new_path: destination,
                digest,
                size,
            });
        }
        Ok(Some(result))
    }
}

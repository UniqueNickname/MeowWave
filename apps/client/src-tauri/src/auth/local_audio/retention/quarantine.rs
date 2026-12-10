use super::*;

pub(super) fn retire(path: &Path, asset: Uuid) -> Option<PathBuf> {
    let target = path.with_file_name(format!("{asset}.retired"));
    if !matches!(target.try_exists(), Ok(false)) || !regular_file(path) {
        return None;
    }
    fs::rename(path, &target).ok()?;
    Some(target)
}

pub(in crate::auth::local_audio) fn restore_if_needed(path: &Path, asset: Uuid) {
    let Some(directory) = path.parent() else {
        return;
    };
    let retired = directory.join(format!("{asset}.retired"));
    if safe_directory(directory) && matches!(path.try_exists(), Ok(false)) && regular_file(&retired)
    {
        let _ = fs::rename(retired, path);
    }
}

pub(super) async fn recover(
    database: &mut SqliteConnection,
    directory: &Path,
) -> Result<(), AudioError> {
    let entries = fs::read_dir(directory).map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.extension().and_then(|ext| ext.to_str()) != Some("retired") || !regular_file(&path)
        {
            continue;
        }
        let Some(id) = path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .and_then(|stem| Uuid::parse_str(stem).ok())
        else {
            continue;
        };
        let expected = format!("{id}.retired");
        if path.file_name().and_then(|name| name.to_str()) != Some(expected.as_str()) {
            continue;
        }
        let extension: Option<String> =
            sqlx::query_scalar("SELECT extension FROM managed_audio WHERE asset_id = ?")
                .bind(id.to_string())
                .fetch_optional(&mut *database)
                .await
                .map_err(storage_error)?;
        if let Some(extension) = extension {
            restore_if_needed(&asset_path(directory, id, &extension)?, id);
        } else {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_uncommitted_retirement_can_be_restored() {
        let directory = tempfile::tempdir().unwrap();
        for extension in ["m4a", "mp3", "flac", "wav"] {
            let id = Uuid::new_v4();
            let path = asset_path(directory.path(), id, extension).unwrap();
            fs::write(&path, b"audio").unwrap();
            let retired = retire(&path, id).unwrap();
            assert!(!path.exists());
            assert!(retired.exists());
            restore_if_needed(&path, id);
            assert_eq!(fs::read(path).unwrap(), b"audio");
            assert!(!retired.exists());
        }
    }
}

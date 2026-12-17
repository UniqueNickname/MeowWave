use super::*;

pub(super) fn retire(directory: &Path, path: &Path, asset: Uuid) -> Option<PathBuf> {
    let target = directory.join(format!("{asset}.retired"));
    if !matches!(target.try_exists(), Ok(false)) || !regular_file(path) {
        return None;
    }
    fs::rename(path, &target).ok()?;
    Some(target)
}

pub(in crate::library::local_audio) fn restore_if_needed(
    directory: &Path,
    path: &Path,
    asset: Uuid,
) {
    let Some(parent) = path.parent() else {
        return;
    };
    let retired = directory.join(format!("{asset}.retired"));
    if safe_directory(directory)
        && safe_directory(parent)
        && matches!(path.try_exists(), Ok(false))
        && regular_file(&retired)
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
        let row: Option<(String, String)> =
            sqlx::query_as("SELECT extension, relative_path FROM managed_audio WHERE asset_id = ?")
                .bind(id.to_string())
                .fetch_optional(&mut *database)
                .await
                .map_err(storage_error)?;
        if let Some((extension, relative)) = row {
            let audio = asset_path(directory, &extension, &relative)?;
            restore_if_needed(directory, &audio, id);
        } else {
            let _ = fs::remove_file(path);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn startup_only_retires_quarantined_assets_after_database_commit() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let mut database = SqliteConnection::connect("sqlite::memory:").await.unwrap();
        sqlx::query("CREATE TABLE managed_audio (asset_id TEXT PRIMARY KEY, extension TEXT NOT NULL, relative_path TEXT NOT NULL)")
            .execute(&mut database)
            .await
            .unwrap();

        let mut assets = Vec::new();
        for title in ["Rolled back", "Committed"] {
            let id = Uuid::new_v4();
            let relative = format!("Artist/Album/{title}.mp3");
            let path = asset_path(root, "mp3", &relative).unwrap();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, title).unwrap();
            sqlx::query("INSERT INTO managed_audio VALUES (?, 'mp3', ?)")
                .bind(id.to_string())
                .bind(relative)
                .execute(&mut database)
                .await
                .unwrap();
            let tombstone = retire(root, &path, id).unwrap();
            assets.push((id, path, tombstone));
        }
        let mut transaction = database.begin().await.unwrap();
        sqlx::query("DELETE FROM managed_audio WHERE asset_id = ?")
            .bind(assets[0].0.to_string())
            .execute(&mut *transaction)
            .await
            .unwrap();
        transaction.rollback().await.unwrap();
        sqlx::query("DELETE FROM managed_audio WHERE asset_id = ?")
            .bind(assets[1].0.to_string())
            .execute(&mut database)
            .await
            .unwrap();
        recover(&mut database, root).await.unwrap();
        recover(&mut database, root).await.unwrap();

        assert_eq!(fs::read(&assets[0].1).unwrap(), b"Rolled back");
        assert!(!assets[1].1.exists());
        assert!(assets.iter().all(|(_, _, tombstone)| !tombstone.exists()));
    }

    #[test]
    fn nested_assets_restore_from_the_profile_root() {
        let directory = tempfile::tempdir().unwrap();
        let id = Uuid::new_v4();
        let relative = "Artist/Album/1-01 - Track.mp3";
        let path = asset_path(directory.path(), "mp3", relative).unwrap();
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, b"audio").unwrap();
        let retired = retire(directory.path(), &path, id).unwrap();
        assert_eq!(retired, directory.path().join(format!("{id}.retired")));
        assert!(!path.exists());
        restore_if_needed(directory.path(), &path, id);
        assert_eq!(fs::read(path).unwrap(), b"audio");
        assert!(!retired.exists());
    }

    #[test]
    fn an_uncommitted_retirement_can_be_restored() {
        let directory = tempfile::tempdir().unwrap();
        for extension in ["m4a", "mp3", "flac", "wav", "aac", "ogg", "opus"] {
            let id = Uuid::new_v4();
            let relative = format!("Artist/Album/Track.{extension}");
            let path = asset_path(directory.path(), extension, &relative).unwrap();
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, b"audio").unwrap();
            let retired = retire(directory.path(), &path, id).unwrap();
            assert!(!path.exists());
            assert!(retired.exists());
            restore_if_needed(directory.path(), &path, id);
            assert_eq!(fs::read(path).unwrap(), b"audio");
            assert!(!retired.exists());
        }
    }
}

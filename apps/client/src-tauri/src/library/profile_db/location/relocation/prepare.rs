use super::*;
use crate::library::local_audio::directory::DirectoryProgress;

pub(super) async fn prepare(root: &Path, value: &mut Move) -> Result<(), AudioError> {
    prepare_with_progress(root, value, |_| {}).await
}

pub(super) async fn prepare_with_progress(
    root: &Path,
    value: &mut Move,
    mut emit: impl FnMut(DirectoryProgress),
) -> Result<(), AudioError> {
    emit(DirectoryProgress::phase("preparing"));
    let source = original_path(root, value);
    let target = destination(root, value);
    if let Some(base) = &value.target.base {
        directory::local_root(base.to_str().ok_or(ERROR)?)?;
    }
    if !value.in_place && exists(&target)? {
        return Err(AudioError::DownloadDirectoryNotEmpty);
    }
    if let Some(old) = &value.old {
        validate_marked(&source, old)?;
    }
    let media = database::source(&source.join("sync.sqlite"), &target).await?;
    validate_trees(&source, media.as_deref(), &target, value.in_place)?;
    let stage = staging(&target, value)?;
    layout::ensure_directory(stage.parent().ok_or(ERROR)?)?;
    let profile_tree = tree::scan(&source, false)?;
    let media_tree = media
        .as_ref()
        .map(|path| tree::scan(path, true))
        .transpose()?;
    let required = profile_tree
        .byte_count()?
        .checked_add(media_tree.as_ref().map_or(Ok(0), tree::Tree::byte_count)?)
        .ok_or(ERROR)?;
    if !exists(&stage)?
        && crate::library::local_audio::auto_download::free_bytes(stage.parent().ok_or(ERROR)?)
            .is_none_or(|free| free < required)
    {
        return Err(ERROR);
    }
    // A previous interruption can leave an incomplete stage. Do not remove
    // or overwrite an unknown file; resume only exact copies or absent files.
    if !exists(&stage)? {
        fs::create_dir(&stage).map_err(|_| ERROR)?;
        write_marker(&stage, &value.target)?;
    } else {
        let marker: Option<Location> = read_json(&stage.join(MARKER))?;
        if marker.as_ref() != Some(&value.target) {
            return Err(AudioError::DownloadDirectoryNotEmpty);
        }
    }
    let partial = stage.join(format!(".meowwave-partial-{}", value.target.movement));
    if fs::symlink_metadata(&partial).is_ok() {
        let metadata = fs::symlink_metadata(&partial).map_err(|_| ERROR)?;
        if !metadata.is_file() || metadata.file_attributes() & 0x400 != 0 {
            return Err(ERROR);
        }
        fs::remove_file(&partial).map_err(|_| ERROR)?;
    }
    let total = profile_tree.file_count() + media_tree.as_ref().map_or(0, tree::Tree::file_count);
    let mut done = 0usize;
    let mut bytes_done = 0u64;
    let mut last = std::time::Instant::now();
    emit(DirectoryProgress::copy(0, total, 0, required));
    let mut progress = |bytes: u64, file_done: bool| {
        bytes_done += bytes;
        if file_done {
            done += 1;
        }
        if done == total || last.elapsed() >= std::time::Duration::from_millis(100) {
            emit(DirectoryProgress::copy(done, total, bytes_done, required));
            last = std::time::Instant::now();
        }
    };
    // A stale default managed tree can coexist with a custom audio root.
    // Preserve it separately, without competing with active relative paths.
    let legacy_name = format!("legacy-managed-audio-{}", value.target.movement);
    let profile_map = |path: &Path| {
        if path == Path::new(MARKER) {
            return None;
        }
        if media.is_some() && path.starts_with("managed-audio") {
            return Some(
                PathBuf::from(&legacy_name).join(path.strip_prefix("managed-audio").ok()?),
            );
        }
        Some(path.to_owned())
    };
    let media_map = |path: &Path| Some(PathBuf::from("managed-audio").join(path));
    let mut shape = tree::Shape::default();
    shape.include(&profile_tree, profile_map)?;
    if let Some(tree) = &media_tree {
        shape.include(tree, media_map)?;
    }
    shape.files.insert(PathBuf::from(MARKER));
    shape.dirs.insert(PathBuf::from("managed-audio"));
    profile_tree.copy(&source, &stage, &partial, profile_map, &mut progress)?;
    if let (Some(media), Some(tree)) = (&media, &media_tree) {
        tree.copy(media, &stage, &partial, media_map, &mut progress)?;
    }
    emit(DirectoryProgress::phase("verifying"));
    layout::ensure_directory(&stage.join("managed-audio"))?;
    shape.verify(&tree::scan(&stage, false)?)?;
    database::prepare_target(&stage.join("sync.sqlite")).await?;
    validate_marked(&stage, &value.target)?;
    // Capture original digests for safe recovery/cleanup and immutable staged
    // digest for a crash after the directory rename, before pointer commit.
    value.profile_digest = Some(profile_tree.digest());
    value.media_digest = media_tree.map(|tree| tree.digest());
    value.stage_digest = Some(tree::scan(&stage, false)?.digest());
    value.media = media;
    value.phase = Phase::Prepared;
    save(root, value)
}

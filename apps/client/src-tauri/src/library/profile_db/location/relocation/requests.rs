use super::*;
use crate::{auth::AuthClient, library::local_audio::LocalAudioProfile};

pub(crate) async fn request(
    auth: &AuthClient,
    root: Option<String>,
) -> Result<Option<Uuid>, AudioError> {
    let profile = LocalAudioProfile::open(auth, None).await?;
    let id = profile_of(&profile.path)?;
    let base = root.as_deref().map(directory::local_root).transpose()?;
    let old = read_location(&auth.data_root, id)?;
    let target = Location::new(id, base, Uuid::new_v4());
    let same_base = old.as_ref().and_then(|p| p.base.as_ref()) == target.base.as_ref();
    let legacy = profile.custom_audio_root().is_some();
    if read_move(&auth.data_root, id)?
        .is_some_and(|value| matches!(value.phase, Phase::Pending | Phase::Prepared))
    {
        return Err(AudioError::DownloadBusy);
    }
    if same_base && !legacy {
        // Already at this authoritative full-profile location. No-op.
        return Ok(None);
    }
    let destination = directory_path(&auth.data_root, id, target.base.as_deref());
    let source = profile.path.parent().ok_or(ERROR)?;
    let media = profile.managed_directory()?;
    let external = (legacy
        && database::path_key(&media)? != database::path_key(&source.join("managed-audio"))?)
    .then_some(media);
    // Resetting an old audio-only custom directory leaves the database at
    // its original location. A journaled replacement of that exact profile
    // directory is safe at startup; its original tree remains a backup
    // until the new pointer commits.
    let same_dir = database::path_key(source)? == database::path_key(&destination)?;
    validate_trees(source, external.as_deref(), &destination, same_dir)?;
    if !same_dir && exists(&destination)? {
        return Err(AudioError::DownloadDirectoryNotEmpty);
    }
    save(
        &auth.data_root,
        &Move {
            version: 1,
            profile: id,
            old,
            target,
            phase: Phase::Pending,
            in_place: same_dir,
            live_prepare: true,
            media: None,
            profile_digest: None,
            media_digest: None,
            stage_digest: None,
            error: None,
            cleanup_pending: false,
        },
    )?;
    Ok(Some(id))
}

pub(crate) async fn cancel(auth: &AuthClient) -> Result<(), AudioError> {
    let profile = LocalAudioProfile::open(auth, None).await?;
    let id = profile_of(&profile.path)?;
    if let Some(mut value) = read_move(&auth.data_root, id)? {
        if value.live_prepare && value.phase == Phase::Pending {
            return Err(AudioError::DownloadBusy);
        }
        // A stage or completed target may contain data: cancelling the journal
        // does not delete it. Pointer state, not the journal, owns the profile.
        if value.phase == Phase::Done {
            return Ok(());
        }
        if requires_recovery(
            &auth.data_root,
            id,
            read_location(&auth.data_root, id)?.as_ref(),
        )? {
            return Err(AudioError::DownloadBusy);
        }
        if value.live_prepare && value.phase == Phase::Prepared {
            return live::cancel_prepared(&auth.data_root, value).await;
        }
        if value.cleanup_pending {
            value.phase = Phase::Done;
            value.error = None;
            save(&auth.data_root, &value)?;
        } else {
            fs::remove_file(journal_path(&auth.data_root, id)).map_err(|_| ERROR)?;
        }
    }
    Ok(())
}

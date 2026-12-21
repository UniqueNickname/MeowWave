use super::{asset_path, digest, LocalAudioProfile, Path, Uuid};

// Verify again before a rejected old report can announce a file. Do not
// change inventory or take the session lock through the disk read.
pub(crate) async fn verified_recovery_asset(
    state: &crate::auth::AuthClient,
    profile_path: &Path,
    device: Uuid,
    recording: Uuid,
) -> Option<String> {
    let mut profile = LocalAudioProfile::open(state, Some(profile_path))
        .await
        .ok()?;
    if profile.device != device {
        return None;
    }
    let asset = profile.managed(recording).await.ok()??;
    let directory = profile.managed_directory().ok()?;
    let path = asset_path(&directory, &asset.extension, &asset.relative_path).ok()?;
    drop(profile);
    tauri::async_runtime::spawn_blocking(move || {
        let (size, hash) = digest(&path).ok()?;
        (size == asset.size_bytes && hash == asset.sha256).then_some(asset.asset_id)
    })
    .await
    .ok()
    .flatten()
}

use super::{digest_bytes, recovery, AuthClient, PreparedAudio, ProfileScope};
use crate::library::local_audio::LocalAudioProfile;

pub(super) async fn prepare(
    state: &AuthClient,
    scope: &ProfileScope,
    receipt: &recovery::Receipt,
) -> Option<PreparedAudio> {
    let hash = digest_bytes(&receipt.object_key)?;
    let size = i64::try_from(receipt.size_bytes).ok()?;
    let extension = recovery::extension(&receipt.mime_type)?;
    let mut profile = LocalAudioProfile::open(state, Some(&scope.path))
        .await
        .ok()?;
    if profile.device != scope.device {
        return None;
    }
    let source = profile.matching_audio(size, &hash).await?;
    drop(profile);
    let mut directory = recovery::stage(scope, receipt)?;
    let path = directory.path().join(format!("audio.{extension}"));
    tauri::async_runtime::spawn_blocking(move || {
        if std::fs::hard_link(&source, &path).is_err() {
            std::fs::copy(source, &path).ok()?;
        }
        if crate::library::local_audio::managed::digest(&path).ok()? != (size, hash) {
            return None;
        }
        directory.disable_cleanup(true);
        Some(PreparedAudio {
            path,
            directory,
            expected_duration_ms: None,
        })
    })
    .await
    .ok()?
}

//! Profile-local duration review; candidates are not verified source hints.
use crate::library::local_profile::{hold_profile_scope, ProfileScope};
use serde::Serialize;
use sqlx::SqliteConnection;
use tauri::State;
use uuid::Uuid;

use crate::{
    audio::AudioError,
    music::{ExternalTrack, MusicProvider},
    {
        auth::AuthClient,
        library::{local_profile::LocalProfile, profile_db::open_database},
    },
};

use super::FileImportRequest;

#[derive(Serialize, sqlx::FromRow)]
pub(crate) struct ReviewCandidate {
    video_id: String,
    title: String,
    channel: Option<String>,
    expected_ms: i64,
    actual_ms: i64,
}

fn error(_: sqlx::Error) -> AudioError {
    AudioError::AudioLinkStorageUnavailable
}

fn valid_discovery(id: &str) -> bool {
    meowwave_native_music::discovery_id::Entity::Track.valid(id)
}

pub(crate) async fn remember(
    auth: &AuthClient,
    scope: &ProfileScope,
    recording: Option<Uuid>,
    discovery: Option<&str>,
    expected: u64,
    tracks: &[ExternalTrack],
) -> Result<usize, AudioError> {
    let discovery = discovery.filter(|id| valid_discovery(id));
    let identity = recording
        .map(|id| format!("r:{id}"))
        .or_else(|| discovery.map(|id| format!("d:{id}")))
        .ok_or(AudioError::ExternalSourceMissing)?;
    if !(1..=1_200_000).contains(&expected) {
        return Ok(0);
    }
    let _lease = hold_profile_scope(auth, scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let mut db = open_database(&scope.path)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let device = scope.device.to_string();
    let recording = recording.map(|id| id.to_string());
    let mut saved = 0;
    for track in tracks.iter().take(32) {
        let Some(actual) = track.duration_ms.filter(|ms| (1..=1_205_000).contains(ms)) else {
            continue;
        };
        if !meowwave_native_music::source_assessment::reviewable_duration(expected, actual)
            || track.provider != MusicProvider::Youtube
            || !track.provider.valid_id(&track.external_id)
        {
            continue;
        }
        let rejected: bool = sqlx::query_scalar(
            "SELECT EXISTS(SELECT 1 FROM duration_source_reviews WHERE device_id=?1
             AND video_id=?2 AND rejected=1 AND (recording_id=?3 OR discovery_id=?4))",
        )
        .bind(&device)
        .bind(&track.external_id)
        .bind(&recording)
        .bind(discovery)
        .fetch_one(&mut db)
        .await
        .map_err(error)?;
        if rejected {
            continue;
        }
        sqlx::query(
            "INSERT INTO duration_source_reviews
             (device_id,identity_key,recording_id,discovery_id,video_id,title,channel,expected_ms,actual_ms)
             VALUES (?,?,?,?,?,?,?,?,?)
             ON CONFLICT(device_id,identity_key,video_id) DO UPDATE SET
                title=excluded.title,channel=excluded.channel,
                expected_ms=excluded.expected_ms,actual_ms=excluded.actual_ms",
        )
        .bind(&device)
        .bind(&identity)
        .bind(&recording)
        .bind(discovery)
        .bind(&track.external_id)
        .bind(track.title.chars().take(300).collect::<String>())
        .bind(
            track
                .channel
                .as_ref()
                .map(|value| value.chars().take(300).collect::<String>()),
        )
        .bind(expected as i64)
        .bind(actual as i64)
        .execute(&mut db)
        .await
        .map_err(error)?;
        saved += 1;
    }
    Ok(saved)
}

async fn list(
    db: &mut SqliteConnection,
    device: Uuid,
    recording: Option<Uuid>,
    discovery: Option<&str>,
) -> Result<Vec<ReviewCandidate>, AudioError> {
    sqlx::query_as(
        "SELECT video_id,max(title) AS title,max(channel) AS channel,
                max(expected_ms) AS expected_ms,max(actual_ms) AS actual_ms
         FROM duration_source_reviews WHERE device_id=?1
           AND (recording_id=?2 OR discovery_id=?3)
         GROUP BY video_id HAVING max(rejected)=0
           AND abs(max(actual_ms)-max(expected_ms)) <= min(60000,max(5000,max(expected_ms)/4))
         ORDER BY abs(max(actual_ms)-max(expected_ms)),video_id LIMIT 20",
    )
    .bind(device.to_string())
    .bind(recording.map(|id| id.to_string()))
    .bind(discovery)
    .fetch_all(db)
    .await
    .map_err(error)
}

#[cfg(windows)]
pub(crate) async fn selected_source(
    auth: &AuthClient,
    scope: &ProfileScope,
    recording: Uuid,
    discovery_id: Option<&str>,
    video_id: &str,
) -> Result<(String, u64), AudioError> {
    let _lease = hold_profile_scope(auth, scope)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let mut db = open_database(&scope.path)
        .await
        .map_err(|_| AudioError::AudioLinkStorageUnavailable)?;
    let selected = list(&mut db, scope.device, Some(recording), discovery_id)
        .await?
        .into_iter()
        .find(|candidate| candidate.video_id == video_id)
        .ok_or(AudioError::ExternalSourceMissing)?;
    Ok((
        selected.title,
        u64::try_from(selected.actual_ms).map_err(|_| AudioError::DownloadIdentityMismatch)?,
    ))
}

#[tauri::command]
pub(crate) async fn download_review_candidates(
    auth: State<'_, AuthClient>,
    recording_id: Option<Uuid>,
    discovery_id: Option<String>,
) -> Result<Vec<ReviewCandidate>, AudioError> {
    let mut profile = LocalProfile::open(&auth, None)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    list(
        &mut profile.database,
        profile.scope.device,
        recording_id,
        discovery_id.as_deref(),
    )
    .await
}

#[tauri::command]
pub(crate) async fn download_review_open(
    auth: State<'_, AuthClient>,
    recording_id: Option<Uuid>,
    discovery_id: Option<String>,
    video_id: String,
) -> Result<(), AudioError> {
    let candidates = download_review_candidates(auth, recording_id, discovery_id).await?;
    let url = review_url(&video_id, &candidates)?;
    #[cfg(windows)]
    {
        tauri::async_runtime::spawn_blocking(move || open_review_url(&url))
            .await
            .map_err(|_| AudioError::ExternalAudioUnavailable)?
    }
    #[cfg(not(windows))]
    {
        let _ = url;
        Err(AudioError::AudioUnavailable)
    }
}

fn review_url(video_id: &str, candidates: &[ReviewCandidate]) -> Result<String, AudioError> {
    if !MusicProvider::Youtube.valid_id(video_id)
        || !candidates.iter().any(|item| item.video_id == video_id)
    {
        return Err(AudioError::ExternalSourceMissing);
    }
    Ok(format!("https://www.youtube.com/watch?v={video_id}"))
}

#[cfg(windows)]
fn open_review_url(url: &str) -> Result<(), AudioError> {
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::{
        System::Com::{
            CoInitializeEx, CoUninitialize, COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE,
        },
        UI::{Shell::ShellExecuteW, WindowsAndMessaging::SW_SHOWNORMAL},
    };

    let url: Vec<u16> = url.encode_utf16().chain(std::iter::once(0)).collect();
    let verb: Vec<u16> = "open".encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: COM is initialized and balanced on this blocking worker.
    // Both strings are NUL-terminated and remain alive for the shell call.
    let result = unsafe {
        let initialized = CoInitializeEx(
            null(),
            (COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) as u32,
        );
        if initialized < 0 {
            return Err(AudioError::ExternalAudioUnavailable);
        }
        let result = ShellExecuteW(
            null_mut(),
            verb.as_ptr(),
            url.as_ptr(),
            null(),
            null(),
            SW_SHOWNORMAL,
        );
        CoUninitialize();
        result as isize
    };
    if result > 32 {
        Ok(())
    } else {
        Err(AudioError::ExternalAudioUnavailable)
    }
}

#[tauri::command]
pub(crate) async fn download_review_decide(
    auth: State<'_, AuthClient>,
    request: FileImportRequest,
    video_id: String,
    mode: String,
) -> Result<Option<String>, AudioError> {
    if !MusicProvider::Youtube.valid_id(&video_id)
        || !matches!(mode.as_str(), "silence" | "cut" | "keep" | "reject")
    {
        return Err(AudioError::ExternalSourceMissing);
    }
    let mut profile = LocalProfile::open(&auth, None)
        .await
        .map_err(|_| AudioError::AudioProfileUnavailable)?;
    let device = profile.scope.device;
    let candidates = list(
        &mut profile.database,
        device,
        request.recording_id,
        request.discovery_id.as_deref(),
    )
    .await?;
    let candidate = candidates
        .iter()
        .find(|item| item.video_id == video_id)
        .ok_or(AudioError::ExternalSourceMissing)?;
    if mode == "reject" {
        sqlx::query(
            "UPDATE duration_source_reviews SET rejected=1 WHERE device_id=?1
             AND video_id=?2 AND (recording_id=?3 OR discovery_id=?4)",
        )
        .bind(device.to_string())
        .bind(&video_id)
        .bind(request.recording_id.map(|id| id.to_string()))
        .bind(&request.discovery_id)
        .execute(&mut profile.database)
        .await
        .map_err(error)?;
        return Ok(None);
    }
    // Identity-only review uses the ordinary manual-link flow with duration
    // verification still enabled. Do not silently convert it to an edit.
    if candidate.actual_ms.abs_diff(candidate.expected_ms) <= 5_000 {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    if mode != "keep" && candidate.actual_ms <= candidate.expected_ms {
        return Err(AudioError::DownloadIdentityMismatch);
    }
    #[cfg(windows)]
    {
        crate::library::local_audio::local_file_queue::insert(
            &mut profile.database,
            device,
            request,
            &video_id,
            Some(&mode),
        )
        .await
        .map(Some)
    }
    #[cfg(not(windows))]
    Err(AudioError::AudioUnavailable)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn review_url_accepts_only_listed_youtube_ids() {
        let candidates = [ReviewCandidate {
            video_id: "abcdefghijk".into(),
            title: "Song".into(),
            channel: None,
            expected_ms: 180_000,
            actual_ms: 181_000,
        }];
        assert_eq!(
            review_url("abcdefghijk", &candidates).unwrap(),
            "https://www.youtube.com/watch?v=abcdefghijk"
        );
        assert!(review_url("ABCDEFGHIJK", &candidates).is_err());
        assert!(review_url("abcdefghijk&x=1", &candidates).is_err());
        assert!(review_url("abcdefghijk", &[]).is_err());
    }

    #[tokio::test]
    async fn review_lists_only_unrejected_candidates_for_the_requested_profile_and_track() {
        let directory = tempfile::tempdir().unwrap();
        let mut db = open_database(&directory.path().join("profile.sqlite"))
            .await
            .unwrap();
        let device = Uuid::new_v4();
        let recording = Uuid::new_v4();
        for (video, rejected) in [("abcdefghijk", false), ("0123456789A", true)] {
            sqlx::query(
                "INSERT INTO duration_source_reviews
                 (device_id,identity_key,recording_id,discovery_id,video_id,title,expected_ms,actual_ms,rejected)
                 VALUES (?, ?, ?, '123', ?, 'Song', 213000, 226000, ?)",
            )
            .bind(device.to_string())
            .bind(format!("r:{recording}"))
            .bind(recording.to_string())
            .bind(video)
            .bind(rejected)
            .execute(&mut db)
            .await
            .unwrap();
        }
        let candidates = list(&mut db, device, Some(recording), Some("123"))
            .await
            .unwrap();
        assert_eq!(candidates.len(), 1);
        assert_eq!(candidates[0].video_id, "abcdefghijk");
        assert!(list(&mut db, Uuid::new_v4(), Some(recording), None)
            .await
            .unwrap()
            .is_empty());
        assert!(list(&mut db, device, Some(Uuid::new_v4()), None)
            .await
            .unwrap()
            .is_empty());
    }
}

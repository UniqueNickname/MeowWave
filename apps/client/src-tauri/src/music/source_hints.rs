//! Profile-local source hints. A hint is never proof that audio is still available.
use meowwave_native_music::search_trace;
use serde::Deserialize;
use sqlx::SqliteConnection;
use tauri::State;

use crate::{
    auth::AuthClient,
    library::{catalog::display_metadata, local_profile::LocalProfile},
};

use super::{ExternalTrack, MusicError};

mod preview;

const MAX_AGE_MS: i64 = 7 * 24 * 60 * 60 * 1000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchAlias {
    title: String,
    artist: String,
    album: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct CandidateKey {
    id: String,
    artist: String,
    title: String,
    duration_ms: u64,
    album: Option<String>,
    #[serde(default)]
    search_aliases: Vec<SearchAlias>,
}

impl CandidateKey {
    fn matches(&self, track: &ExternalTrack) -> bool {
        use meowwave_native_music::matching::{matches_release_track, matches_track};

        if track.provider == meowwave_native_music::MusicProvider::Bandcamp
            && meowwave_native_music::discovery_id::Entity::Track
                .bandcamp_number(&self.id)
                .is_some_and(|id| !track.external_id.starts_with(&format!("{id}:")))
        {
            return false;
        }
        if track.provider == meowwave_native_music::MusicProvider::Netease
            && meowwave_native_music::discovery_id::Entity::Track
                .netease_number(&self.id)
                .is_some_and(|id| track.external_id != id.to_string())
        {
            return false;
        }
        let matches = |artist: &str, title: &str, album: Option<&str>| {
            album.filter(|album| valid_text(album, 300)).map_or_else(
                || matches_track(artist, title, self.duration_ms, track),
                |album| matches_release_track(artist, title, album, self.duration_ms, track),
            )
        };
        if !meowwave_native_music::matching::candidate_versions_compatible(
            &self.artist,
            &self.title,
            track,
        ) {
            return false;
        }
        matches(&self.artist, &self.title, self.album.as_deref())
            || self.search_aliases.iter().any(|alias| {
                let album = alias.album.as_deref().or(self.album.as_deref());
                matches(&alias.artist, &alias.title, album)
                    || matches(&self.artist, &alias.title, album)
                    || matches(&alias.artist, &alias.title, self.album.as_deref())
            })
    }

    fn key(&self) -> Result<String, MusicError> {
        if !meowwave_native_music::discovery_id::Entity::Track.valid(&self.id)
            || !valid_text(&self.artist, 128)
            || !valid_text(&self.title, 300)
            || !(1000..=1200000).contains(&self.duration_ms)
            || self.search_aliases.len() > 6
            || self.search_aliases.iter().any(|alias| {
                !valid_text(&alias.artist, 128)
                    || !valid_text(&alias.title, 300)
                    || alias
                        .album
                        .as_deref()
                        .is_some_and(|album| !valid_text(album, 300))
            })
        {
            return Err(MusicError::InvalidQuery);
        }
        serde_json::to_string(&(&self.id, &self.artist, &self.title, self.duration_ms))
            .map_err(|_| MusicError::InvalidQuery)
    }
}

fn valid_text(value: &str, max: usize) -> bool {
    !value.trim().is_empty() && value.chars().count() <= max && !value.chars().any(char::is_control)
}

fn valid_track(track: &ExternalTrack) -> bool {
    invalid_track_reason(track).is_none()
}

fn invalid_track_reason(track: &ExternalTrack) -> Option<&'static str> {
    if !track.provider.valid_id(&track.external_id) {
        Some("invalid_id")
    } else if !valid_text(&track.title, 300) {
        Some("invalid_title")
    } else if track.artists.len() > 20
        || track.artists.iter().any(|artist| !valid_text(artist, 128))
    {
        Some("invalid_artist_credits")
    } else if track
        .channel
        .as_ref()
        .is_some_and(|channel| !valid_text(channel, 300))
    {
        Some("invalid_channel")
    } else if track.duration_ms.is_none() {
        Some("missing_duration")
    } else if track
        .duration_ms
        .is_none_or(|duration| !(1000..=1200000).contains(&duration))
    {
        Some("duration_outside_supported_range")
    } else {
        None
    }
}

fn now_ms() -> Result<i64, MusicError> {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .ok()
        .and_then(|duration| i64::try_from(duration.as_millis()).ok())
        .ok_or(MusicError::ProviderFailed)
}

async fn read(
    db: &mut SqliteConnection,
    key: &str,
    now: i64,
) -> Result<Option<ExternalTrack>, MusicError> {
    let payload: Option<String> = sqlx::query_scalar(
        "SELECT payload FROM discovery_source_hints WHERE candidate_key = ?
         AND observed_at BETWEEN ? AND ?",
    )
    .bind(key)
    .bind(now.saturating_sub(MAX_AGE_MS))
    .bind(now)
    .fetch_optional(db)
    .await
    .map_err(|_| MusicError::ProviderFailed)?;
    Ok(payload
        .and_then(|payload| serde_json::from_str::<ExternalTrack>(&payload).ok())
        .filter(valid_track))
}

async fn store(
    db: &mut SqliteConnection,
    key: &str,
    track: &ExternalTrack,
    now: i64,
) -> Result<(), MusicError> {
    let payload = serde_json::to_string(track).map_err(|_| MusicError::InvalidQuery)?;
    sqlx::query(
        "INSERT INTO discovery_source_hints (candidate_key, payload, observed_at)
         VALUES (?, ?, ?) ON CONFLICT(candidate_key) DO UPDATE SET
         payload = excluded.payload, observed_at = excluded.observed_at",
    )
    .bind(key)
    .bind(payload)
    .bind(now)
    .execute(&mut *db)
    .await
    .map_err(|_| MusicError::ProviderFailed)?;
    sqlx::query("DELETE FROM discovery_source_hints WHERE observed_at < ? OR observed_at > ?")
        .bind(now.saturating_sub(MAX_AGE_MS))
        .bind(now)
        .execute(&mut *db)
        .await
        .map_err(|_| MusicError::ProviderFailed)?;
    sqlx::query(
        "DELETE FROM discovery_source_hints WHERE candidate_key IN
         (SELECT candidate_key FROM discovery_source_hints ORDER BY observed_at DESC,
          candidate_key DESC LIMIT -1 OFFSET 2048)",
    )
    .execute(db)
    .await
    .map_err(|_| MusicError::ProviderFailed)?;
    Ok(())
}

#[tauri::command]
pub(crate) async fn match_discovery_candidates(
    auth: State<'_, AuthClient>,
    candidate: CandidateKey,
    tracks: Vec<ExternalTrack>,
    review_only: Option<bool>,
) -> Result<Vec<ExternalTrack>, MusicError> {
    candidate.key()?;
    if tracks.len() > 32 {
        return Err(MusicError::InvalidQuery);
    }
    if review_only.unwrap_or(false) {
        return Ok(preview::rank(&candidate, tracks));
    }
    let trace_track = super::search_trace::TraceTrack::new(
        &candidate.title,
        &candidate.artist,
        Some(candidate.duration_ms),
    );
    let trace = super::search_trace::for_request(&auth, Some(&trace_track)).await;
    if let Some(trace) = &trace {
        trace.record(
            "matching_target",
            serde_json::json!({
                "album": candidate.album.as_deref().map(|name| search_trace::label(name, 300)),
                "aliases": candidate.search_aliases.iter().map(|alias| serde_json::json!({
                    "artist": search_trace::label(&alias.artist, 128),
                    "title": search_trace::label(&alias.title, 300),
                    "album": alias.album.as_deref().map(|name| search_trace::label(name, 300)),
                })).collect::<Vec<_>>(),
            }),
        );
    }
    let mut matches = Vec::new();
    for track in tracks {
        let invalid = invalid_track_reason(&track);
        let matched = invalid.is_none() && candidate.matches(&track);
        if let Some(trace) = &trace {
            let mut identity = track.clone();
            identity.duration_ms = Some(candidate.duration_ms);
            trace.record(
                "metadata_match",
                meowwave_native_music::source_assessment::trace_fields(
                    &candidate.artist,
                    &candidate.title,
                    &track,
                    candidate.duration_ms,
                    candidate.matches(&identity),
                    invalid,
                    matched,
                ),
            );
        }
        if matched {
            let title: String = track.title.chars().take(100).collect();
            eprintln!(
                "meowwave: candidate matched {:?}: id={}, title={title:?}, duration_ms={:?}, expected_ms={}",
                track.provider, track.external_id, track.duration_ms, candidate.duration_ms
            );
            matches.push(track);
        } else {
            // Metadata only; do not log source URLs, headers or credentials.
            let title: String = track.title.chars().take(100).collect();
            let artist: String = track
                .channel
                .as_deref()
                .unwrap_or("")
                .chars()
                .take(100)
                .collect();
            eprintln!(
                "meowwave: candidate rejected {:?}: title={title:?}, artist={artist:?}, duration_ms={:?}, expected_ms={}",
                track.provider, track.duration_ms, candidate.duration_ms
            );
        }
    }
    matches.sort_by_key(|track| {
        let rank = |artist, title| {
            meowwave_native_music::matching::source_rank(
                artist,
                title,
                candidate.duration_ms,
                track,
            )
        };
        let best = candidate
            .search_aliases
            .iter()
            .map(|alias| rank(&alias.artist, &alias.title))
            .max()
            .unwrap_or(0)
            .max(rank(&candidate.artist, &candidate.title));
        std::cmp::Reverse(best)
    });
    Ok(matches)
}

// Persist only explicitly reviewable candidates, never a verified source hint.
#[tauri::command]
pub(crate) async fn remember_duration_candidates(
    auth: State<'_, AuthClient>,
    candidate: CandidateKey,
    tracks: Vec<ExternalTrack>,
) -> Result<usize, MusicError> {
    candidate.key()?;
    if tracks.len() > 32 {
        return Err(MusicError::InvalidQuery);
    }
    let mismatches = tracks
        .into_iter()
        .filter(|track| {
            if !valid_track(track)
                || !meowwave_native_music::source_assessment::review_versions_compatible(
                    &candidate.title,
                    &track.title,
                )
                || !track.duration_ms.is_some_and(|actual| {
                    meowwave_native_music::source_assessment::reviewable_duration(
                        candidate.duration_ms,
                        actual,
                    )
                })
            {
                return false;
            }
            if meowwave_native_music::source_assessment::requires_review(
                &candidate.artist,
                &candidate.title,
                candidate.duration_ms,
                track,
            ) || candidate.search_aliases.iter().any(|alias| {
                meowwave_native_music::source_assessment::requires_review(
                    &alias.artist,
                    &alias.title,
                    candidate.duration_ms,
                    track,
                )
            }) {
                return true;
            }
            if track.provider != super::MusicProvider::Youtube
                || track
                    .duration_ms
                    .is_none_or(|ms| ms.abs_diff(candidate.duration_ms) <= 5_000)
            {
                return false;
            }
            let mut identity = track.clone();
            identity.duration_ms = Some(candidate.duration_ms);
            candidate.matches(&identity)
        })
        .collect::<Vec<_>>();
    if mismatches.is_empty() {
        return Ok(0);
    }
    let scope = crate::library::local_profile::profile_scope(&auth)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    crate::downloads::local_file::review::remember(
        &auth,
        &scope,
        None,
        Some(&candidate.id),
        candidate.duration_ms,
        &mismatches,
    )
    .await
    .map_err(|_| MusicError::ProviderFailed)
}

#[tauri::command]
pub(crate) async fn discovery_source_hint(
    auth: State<'_, AuthClient>,
    candidate: CandidateKey,
) -> Result<Option<ExternalTrack>, MusicError> {
    let key = candidate.key()?;
    let mut profile = LocalProfile::open(&auth, None)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    Ok(read(&mut profile.database, &key, now_ms()?)
        .await?
        .filter(|track| candidate.matches(track)))
}

#[tauri::command]
pub(crate) async fn remember_discovery_source(
    auth: State<'_, AuthClient>,
    candidate: CandidateKey,
    track: ExternalTrack,
    album: Option<String>,
    artwork_url: Option<String>,
    artist_artwork_url: Option<String>,
) -> Result<(), MusicError> {
    let key = candidate.key()?;
    if !valid_track(&track) || !candidate.matches(&track) {
        return Err(MusicError::InvalidQuery);
    }
    let mut profile = LocalProfile::open(&auth, None)
        .await
        .map_err(|_| MusicError::AuthRequired)?;
    store(&mut profile.database, &key, &track, now_ms()?).await?;
    // A verified source hint can repair metadata of an existing local observation.
    // Do not create a new canonical recording or download while prefetching.
    let device = profile.scope.device;
    display_metadata::save(
        &mut profile.database,
        device,
        track.provider,
        &track.external_id,
        display_metadata::DisplayMetadata {
            title: candidate.title,
            artist: candidate.artist,
            discovery_id: Some(candidate.id),
            artist_id: None,
            album_id: None,
            album,
            artwork_url,
            artist_artwork_url,
            cover_data: None,
        },
    )
    .await
    .map_err(|_| MusicError::ProviderFailed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{library::profile_db::open_database, music::MusicProvider};

    #[test]
    fn localized_title_matches_only_the_verified_alias_and_correct_version() {
        let mut candidate: CandidateKey = serde_json::from_value(serde_json::json!({
            "id": "123", "artist": "ATLUS Sound Team", "title": "Normal -jingle-",
            "duration_ms": 49000
        }))
        .unwrap();
        let mut track = ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "abcdefghijk".into(),
            title: "通常 -jingle-".into(),
            channel: Some("ATLUS Sound Team - Topic".into()),
            artists: Vec::new(),
            duration_ms: Some(48_000),
        };
        assert!(!candidate.matches(&track));
        candidate.search_aliases.push(SearchAlias {
            title: track.title.clone(),
            artist: "アトラスサウンドチーム".into(),
            album: None,
        });
        assert!(candidate.matches(&track));
        track.title = "通常 -jingle- (Live)".into();
        assert!(!candidate.matches(&track));
        track.title = "通常 -jingle-".into();
        track.duration_ms = Some(60_000);
        assert!(!candidate.matches(&track));
        track.duration_ms = Some(48_000);
        track.channel = Some("Other Artist".into());
        assert!(!candidate.matches(&track));
    }

    #[tokio::test]
    async fn hints_survive_reopen_expire_and_remain_profile_local() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("first.sqlite");
        let mut db = open_database(&path).await.unwrap();
        let track = ExternalTrack {
            provider: MusicProvider::HitmosFm,
            external_id: "123".into(),
            title: "Song".into(),
            channel: Some("Artist".into()),
            artists: Vec::new(),
            duration_ms: Some(180000),
        };
        let now = MAX_AGE_MS + 100;
        store(&mut db, "key", &track, now).await.unwrap();
        drop(db);
        let mut db = open_database(&path).await.unwrap();
        assert_eq!(
            read(&mut db, "key", now + 1)
                .await
                .unwrap()
                .unwrap()
                .external_id,
            "123"
        );
        assert!(read(&mut db, "key", now + MAX_AGE_MS + 1)
            .await
            .unwrap()
            .is_none());
        let mut other = open_database(&root.path().join("second.sqlite"))
            .await
            .unwrap();
        assert!(read(&mut other, "key", now + 1).await.unwrap().is_none());
    }
}

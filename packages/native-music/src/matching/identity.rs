//! Identity matching independent of duration and source ranking.
use super::theme_video::{quoted_theme_credit, theme_video_title};
use super::{
    artist_matches, channel_name, display_title, normalize, recording_credit, title_matches,
    versions, video_credit,
};
use crate::{ExternalTrack, MusicProvider};

fn split_credit(value: &str) -> Option<(&str, &str)> {
    let separators = [" - ", " – ", " — "];
    let (artist, title) = separators
        .iter()
        .find_map(|separator| value.split_once(*separator))?;
    let artist = artist.trim();
    let title = title.trim();
    if artist.is_empty()
        || title.is_empty()
        || separators
            .iter()
            .any(|separator| artist.contains(*separator) || title.contains(*separator))
    {
        return None;
    }
    Some((artist, title))
}

pub(super) fn split_title_credit(value: &str) -> Option<(&str, &str)> {
    split_credit(value)
}

pub fn matches_identity(artist: &str, title: &str, candidate: &ExternalTrack) -> bool {
    if !candidate.provider.valid_id(&candidate.external_id) {
        return false;
    }
    if !versions::compatible(title, &candidate.title) {
        return super::performer_cover::matches(artist, title, candidate);
    }
    let target_title = display_title(title);
    if recording_credit::matches(artist, target_title, candidate) {
        return true;
    }
    if candidate.provider == MusicProvider::Youtube
        && video_credit::matches(artist, target_title, candidate)
    {
        return true;
    }
    if candidate.provider == MusicProvider::Youtube
        && quoted_theme_credit(&candidate.title).is_some_and(|(credit, name)| {
            artist_matches(artist, credit) && title_matches(target_title, name)
        })
    {
        return true;
    }
    let candidate_title = display_title(if candidate.provider == MusicProvider::Youtube {
        theme_video_title(&candidate.title)
    } else {
        &candidate.title
    });
    let channel = channel_name(candidate.channel.as_deref().unwrap_or_default());
    if title_matches(target_title, candidate_title) {
        let credited = candidate
            .artists
            .iter()
            .any(|credit| artist_matches(artist, credit));
        if artist_matches(artist, channel) || credited {
            return true;
        }
        if candidate.provider == MusicProvider::Youtube {
            let lower = channel.to_lowercase();
            if let Some(prefix) = lower.strip_suffix("vevo") {
                let left = normalize(artist, true).replace(' ', "");
                if !left.is_empty() && left == normalize(prefix, true).replace(' ', "") {
                    return true;
                }
            }
        }
    }
    matches!(
        candidate.provider,
        MusicProvider::Youtube | MusicProvider::Soundcloud
    ) && split_credit(candidate_title).is_some_and(|(credit, name)| {
        (artist_matches(artist, credit) && title_matches(target_title, name))
            || (artist_matches(artist, name) && title_matches(target_title, credit))
    })
}

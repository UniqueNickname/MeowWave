//! Bounded, process-local cache of public video metadata. Never stores audio,
//! credentials, signed media URLs, search queries or availability failures.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use crate::ExternalTrack;

const TTL: Duration = Duration::from_secs(300);
const MAX_ENTRIES: usize = 256;
type Cache = HashMap<String, (Instant, ExternalTrack)>;
static CACHE: OnceLock<Mutex<Cache>> = OnceLock::new();

pub(super) fn get(id: &str) -> Option<ExternalTrack> {
    let mut cache = CACHE.get_or_init(Default::default).lock().ok()?;
    cache.retain(|_, (stored, _)| stored.elapsed() < TTL);
    cache.get(id).map(|(_, track)| track.clone())
}

pub(super) fn put(track: ExternalTrack) {
    let Ok(mut cache) = CACHE.get_or_init(Default::default).lock() else {
        return;
    };
    cache.retain(|_, (stored, _)| stored.elapsed() < TTL);
    if cache.len() >= MAX_ENTRIES {
        if let Some(oldest) = cache.iter().min_by_key(|(_, (time, _))| *time).map(|(key, _)| key.clone()) {
            cache.remove(&oldest);
        }
    }
    cache.insert(track.external_id.clone(), (Instant::now(), track));
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::MusicProvider;

    #[test]
    fn public_metadata_is_reused_and_can_be_replaced() {
        let mut track = ExternalTrack {
            provider: MusicProvider::Youtube,
            external_id: "cacheTest01".into(),
            title: "Song".into(),
            channel: None,
            artists: Vec::new(),
            duration_ms: Some(180_000),
        };
        put(track.clone());
        assert_eq!(get(&track.external_id).unwrap().title, "Song");
        track.artists.push("Artist".into());
        put(track.clone());
        assert_eq!(get(&track.external_id).unwrap().artists, ["Artist"]);
    }
}

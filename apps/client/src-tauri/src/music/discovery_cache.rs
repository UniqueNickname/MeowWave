use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

use crate::library::local_profile::ProfileScope;

use super::{ExternalTrack, MusicProvider, MusicSearchProvider};

const SEARCH_TTL: Duration = Duration::from_secs(120);
const EMPTY_SEARCH_TTL: Duration = Duration::from_secs(20);
const AUDIO_TTL: Duration = Duration::from_secs(60);
const SEARCH_LIMIT: usize = 32;
const AUDIO_LIMIT: usize = 256;

struct Entry<K, V> {
    key: K,
    value: V,
    expires: Instant,
}

struct Cache<K, V> {
    entries: VecDeque<Entry<K, V>>,
}

impl<K, V> Default for Cache<K, V> {
    fn default() -> Self {
        Self {
            entries: VecDeque::new(),
        }
    }
}

impl<K: PartialEq, V: Clone> Cache<K, V> {
    fn get(&mut self, key: &K, now: Instant) -> Option<V> {
        self.entries.retain(|entry| entry.expires > now);
        let index = self.entries.iter().position(|entry| &entry.key == key)?;
        let entry = self.entries.remove(index)?;
        let value = entry.value.clone();
        self.entries.push_back(entry);
        Some(value)
    }

    fn put(&mut self, key: K, value: V, now: Instant, ttl: Duration, limit: usize) {
        self.entries
            .retain(|entry| entry.expires > now && entry.key != key);
        while self.entries.len() >= limit {
            self.entries.pop_front();
        }
        self.entries.push_back(Entry {
            key,
            value,
            expires: now + ttl,
        });
    }
}

fn search_key(query: &str) -> String {
    query
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

#[derive(Default)]
pub(super) struct DiscoveryCache {
    searches: Cache<(ProfileScope, MusicSearchProvider, String), Vec<ExternalTrack>>,
    available: Cache<(ProfileScope, MusicProvider, String), ()>,
}

impl DiscoveryCache {
    pub(super) fn search(
        &mut self,
        scope: &ProfileScope,
        provider: MusicSearchProvider,
        query: &str,
    ) -> Option<Vec<ExternalTrack>> {
        self.searches.get(
            &(scope.clone(), provider, search_key(query)),
            Instant::now(),
        )
    }

    pub(super) fn remember_search(
        &mut self,
        scope: ProfileScope,
        provider: MusicSearchProvider,
        query: String,
        tracks: Vec<ExternalTrack>,
    ) {
        let ttl = if tracks.is_empty() {
            EMPTY_SEARCH_TTL
        } else if provider == MusicSearchProvider::YoutubeMusicAlbum {
            Duration::from_secs(600)
        } else {
            SEARCH_TTL
        };
        self.searches.put(
            (scope, provider, search_key(&query)),
            tracks,
            Instant::now(),
            ttl,
            SEARCH_LIMIT,
        );
    }

    pub(super) fn available(
        &mut self,
        scope: &ProfileScope,
        provider: MusicProvider,
        id: &str,
    ) -> bool {
        self.available
            .get(&(scope.clone(), provider, id.to_owned()), Instant::now())
            .is_some()
    }

    pub(super) fn remember_available(
        &mut self,
        scope: ProfileScope,
        provider: MusicProvider,
        id: String,
    ) {
        self.available.put(
            (scope, provider, id),
            (),
            Instant::now(),
            AUDIO_TTL,
            AUDIO_LIMIT,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expires_entries_and_bounds_cache_without_extending_ttl_on_read() {
        let start = Instant::now();
        let ttl = Duration::from_secs(10);
        let mut cache = Cache::default();
        cache.put("a", 1, start, ttl, 2);
        cache.put("b", 2, start, ttl, 2);
        assert_eq!(cache.get(&"a", start + Duration::from_secs(5)), Some(1));
        cache.put("c", 3, start + Duration::from_secs(5), ttl, 2);
        assert_eq!(cache.get(&"b", start + Duration::from_secs(5)), None);
        assert_eq!(cache.get(&"a", start + ttl), None);
        assert_eq!(cache.get(&"c", start + ttl), Some(3));
    }

    #[test]
    fn an_empty_response_expires_before_a_successful_search() {
        let mut cache = DiscoveryCache::default();
        let scope = ProfileScope {
            path: "fixture".into(),
            device: uuid::Uuid::nil(),
        };
        let provider = MusicSearchProvider::Soundcloud;
        cache.remember_search(scope.clone(), provider, "Artist Song".into(), Vec::new());
        cache.remember_search(
            scope.clone(),
            provider,
            "Another Song".into(),
            vec![ExternalTrack {
                provider: MusicProvider::Soundcloud,
                external_id: "42".into(),
                title: "Another Song".into(),
                channel: None,
                artists: vec!["Artist".into()],
                duration_ms: Some(1000),
            }],
        );
        let now = Instant::now() + Duration::from_secs(21);
        assert!(cache
            .searches
            .get(&(scope.clone(), provider, "artist song".into()), now)
            .is_none());
        assert!(cache
            .searches
            .get(&(scope, provider, "another song".into()), now)
            .is_some());
    }

    #[test]
    fn never_shares_a_cached_result_between_profiles_or_providers() {
        let mut cache = DiscoveryCache::default();
        let first = ProfileScope {
            path: "first".into(),
            device: uuid::Uuid::nil(),
        };
        let second = ProfileScope {
            path: "second".into(),
            device: uuid::Uuid::nil(),
        };
        cache.remember_search(
            first.clone(),
            MusicSearchProvider::Youtube,
            "Aikko не спать".into(),
            Vec::new(),
        );
        assert!(cache
            .search(&first, MusicSearchProvider::Youtube, "aikko   не спать")
            .is_some());
        assert!(cache
            .search(&second, MusicSearchProvider::Youtube, "aikko не спать")
            .is_none());
        assert!(cache
            .search(&first, MusicSearchProvider::YoutubeMusic, "aikko не спать")
            .is_none());
        cache.remember_available(first.clone(), MusicProvider::HitmosFm, "123".into());
        assert!(cache.available(&first, MusicProvider::HitmosFm, "123"));
        assert!(!cache.available(&second, MusicProvider::HitmosFm, "123"));
        assert!(!cache.available(&first, MusicProvider::Soundcloud, "123"));
    }
}

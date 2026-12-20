//! Bounded session-only playback buffers. Never part of managed downloads.
use crate::library::local_profile::ProfileScope;
use std::{
    collections::VecDeque,
    sync::Arc,
    time::{Duration, Instant},
};

use crate::{library::catalog::external::SourceInput, music::PreparedAudio};

const MAX_TRACKS: usize = 4;
const TTL: Duration = Duration::from_secs(600);

struct Entry {
    scope: ProfileScope,
    source: SourceInput,
    audio: Arc<PreparedAudio>,
    touched: Instant,
}

#[derive(Default)]
pub(super) struct RecentAudio {
    entries: VecDeque<Entry>,
}

impl RecentAudio {
    pub(super) fn prune(&mut self, scope: Option<&ProfileScope>) {
        self.entries.retain(|entry| {
            scope == Some(&entry.scope)
                && entry.touched.elapsed() < TTL
                && entry.audio.path.is_file()
        });
    }

    pub(super) fn get(
        &mut self,
        scope: &ProfileScope,
        source: &SourceInput,
    ) -> Option<Arc<PreparedAudio>> {
        self.prune(Some(scope));
        let index = self
            .entries
            .iter()
            .position(|entry| same(entry, scope, source))?;
        let mut entry = self.entries.remove(index)?;
        entry.touched = Instant::now();
        let audio = entry.audio.clone();
        self.entries.push_back(entry);
        Some(audio)
    }

    pub(super) fn remove(&mut self, scope: &ProfileScope, source: &SourceInput) {
        self.entries.retain(|entry| !same(entry, scope, source));
    }

    pub(super) fn put(
        &mut self,
        scope: &ProfileScope,
        source: SourceInput,
        audio: Arc<PreparedAudio>,
    ) {
        self.prune(Some(scope));
        self.remove(scope, &source);
        self.entries.push_back(Entry {
            scope: scope.clone(),
            source,
            audio,
            touched: Instant::now(),
        });
        while self.entries.len() > MAX_TRACKS {
            self.entries.pop_front();
        }
    }
}

fn same(entry: &Entry, scope: &ProfileScope, source: &SourceInput) -> bool {
    &entry.scope == scope
        && entry.source.provider == source.provider
        && entry.source.external_key == source.external_key
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::music::MusicProvider;

    #[test]
    fn reuses_exact_source_and_isolates_profiles() {
        let scope = ProfileScope {
            path: "one".into(),
            device: uuid::Uuid::nil(),
        };
        let other = ProfileScope {
            path: "two".into(),
            device: uuid::Uuid::nil(),
        };
        let source = SourceInput {
            provider: MusicProvider::HitmosFm,
            external_key: "123".into(),
        };
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("audio.mp3");
        std::fs::write(&path, b"fixture").unwrap();
        let audio = Arc::new(PreparedAudio {
            path,
            directory,
            expected_duration_ms: None,
        });
        let mut recent = RecentAudio::default();
        recent.put(&scope, source.clone(), audio.clone());
        assert!(Arc::ptr_eq(&recent.get(&scope, &source).unwrap(), &audio));
        assert!(recent.get(&other, &source).is_none());
        assert!(recent.get(&scope, &source).is_none());
    }

    #[test]
    fn temporary_audio_is_bounded_and_expires() {
        let scope = ProfileScope {
            path: "profile".into(),
            device: uuid::Uuid::nil(),
        };
        let mut recent = RecentAudio::default();
        for index in 1..=MAX_TRACKS + 1 {
            let directory = tempfile::tempdir().unwrap();
            let path = directory.path().join("audio.mp3");
            std::fs::write(&path, b"fixture").unwrap();
            let source = SourceInput {
                provider: MusicProvider::HitmosFm,
                external_key: index.to_string(),
            };
            recent.put(
                &scope,
                source,
                Arc::new(PreparedAudio {
                    path,
                    directory,
                    expected_duration_ms: None,
                }),
            );
        }
        assert_eq!(recent.entries.len(), MAX_TRACKS);
        assert_eq!(recent.entries.front().unwrap().source.external_key, "2");
        recent.entries.front_mut().unwrap().touched = Instant::now() - TTL;
        recent.prune(Some(&scope));
        assert_eq!(recent.entries.len(), MAX_TRACKS - 1);
    }
}

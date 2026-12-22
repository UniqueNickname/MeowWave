use super::*;

impl Index {
    pub(in crate::catalog::metadata_api::yandex_import) fn renew(
        self,
        groups: Vec<DiscoveryArtist>,
        partial: bool,
    ) -> Self {
        let mut next = Self::new(
            self.aliases.first().cloned().unwrap_or_default(),
            groups,
            partial,
        );
        next.aliases = self.aliases;
        next.partial |= next.groups.is_empty();
        next.baseline = Some(Baseline {
            albums: self.albums,
            release_tracks: self.release_tracks,
            legacy_tracks: self.tracks,
            partial: self.partial,
        });
        next
    }

    pub(in crate::catalog::metadata_api::yandex_import) fn previous_fingerprints(
        &self,
        root: &str,
    ) -> Option<BTreeMap<String, String>> {
        let old = self.baseline.as_ref().filter(|old| !old.partial)?;
        Some(
            old.albums
                .iter()
                .filter(|r| r.root == root && r.verified)
                .filter_map(|r| Some((r.id.clone(), r.fingerprint.clone()?)))
                .collect(),
        )
    }

    pub(in crate::catalog::metadata_api::yandex_import) fn store_release(
        &mut self,
        release: &ReleaseRef,
        choices: Vec<TrackChoice>,
        partial: bool,
    ) {
        let old = self.release_tracks.remove(&release.id);
        let remaining = MAX_TRACKS.saturating_sub(
            self.tracks.len() + self.release_tracks.values().map(Vec::len).sum::<usize>(),
        );
        let incomplete = partial
            || choices.is_empty()
            || choices.len() > remaining
            || release
                .track_count
                .is_some_and(|count| count != choices.len() as u64);
        self.partial |= incomplete;
        self.albums[self.next_album].verified = !incomplete;
        let choices = if incomplete && choices.is_empty() {
            old.unwrap_or_default()
        } else {
            choices
        };
        self.release_tracks.insert(
            release.id.clone(),
            choices.into_iter().take(remaining).collect(),
        );
    }

    pub(in crate::catalog::metadata_api::yandex_import) fn finish_listing(&mut self) {
        if self.next_group < self.groups.len() {
            return;
        }
        let Some(mut old) = self.baseline.take() else {
            return;
        };
        let mut unchanged = Vec::new();
        let mut pending = Vec::new();
        let old_refs: BTreeMap<_, _> = old.albums.iter().map(|r| (r.id.as_str(), r)).collect();
        let mut observed = HashSet::new();
        for mut release in std::mem::take(&mut self.albums) {
            observed.insert(release.id.clone());
            let reused = old_refs.get(release.id.as_str()).and_then(|prior| {
                let same_card = prior.title == release.title
                    && prior.kind == release.kind
                    && prior.root == release.root;
                if same_card
                    && prior.verified
                    && prior.fingerprint.is_some()
                    && prior.fingerprint == release.fingerprint
                {
                    old.release_tracks.remove(&release.id)
                } else if same_card && prior.fingerprint.is_none() && !old.partial {
                    // A legacy flattened index can be upgraded only when its
                    // release membership is unambiguous and the new count corroborates completeness.
                    legacy_release(&old.albums, &old.legacy_tracks, &release)
                } else {
                    None
                }
            });
            if let Some(tracks) = reused.filter(|tracks| {
                self.tracks.len()
                    + self.release_tracks.values().map(Vec::len).sum::<usize>()
                    + tracks.len()
                    <= MAX_TRACKS
            }) {
                release.verified = true;
                self.release_tracks.insert(release.id.clone(), tracks);
                unchanged.push(release);
            } else {
                // Preserve the previous tracklist as a partial fallback when the
                // unchanged presentation's refresh request fails. A successful
                // response replaces it and re-establishes completeness.
                if old_refs.get(release.id.as_str()).is_some_and(|prior| {
                    prior.title == release.title
                        && prior.kind == release.kind
                        && prior.root == release.root
                }) {
                    if let Some(tracks) = old.release_tracks.remove(&release.id).filter(|tracks| {
                        self.tracks.len()
                            + self.release_tracks.values().map(Vec::len).sum::<usize>()
                            + tracks.len()
                            <= MAX_TRACKS
                    }) {
                        self.release_tracks.insert(release.id.clone(), tracks);
                    }
                }
                pending.push(release);
            }
        }
        // A failed listing is not evidence that an old release disappeared.
        // Keep its earlier index, and retry on the next daily refresh.
        if self.partial {
            for release in old.albums.into_iter().filter(|r| !observed.contains(&r.id)) {
                if let Some(tracks) = old.release_tracks.remove(&release.id) {
                    if unchanged.len() + pending.len() >= MAX_ALBUMS {
                        break;
                    }
                    if self.tracks.len()
                        + self.release_tracks.values().map(Vec::len).sum::<usize>()
                        + tracks.len()
                        <= MAX_TRACKS
                    {
                        self.release_tracks.insert(release.id.clone(), tracks);
                        unchanged.push(release);
                    }
                }
            }
            // If every listing failed, retain prior top-track (or legacy
            // flattened) evidence; do not revive stale changed-release tracks
            // when current provider cards were successfully observed.
            if observed.is_empty() {
                self.add_tracks(old.legacy_tracks);
            }
        }
        self.next_album = unchanged.len();
        unchanged.extend(pending);
        self.albums = unchanged;
    }
}

fn legacy_release(
    albums: &[ReleaseRef],
    tracks: &[TrackChoice],
    release: &ReleaseRef,
) -> Option<Vec<TrackChoice>> {
    let source = album_source(&release.id)?;
    let count = release.track_count.filter(|&count| count > 0)?;
    let unique = albums
        .iter()
        .filter(|other| {
            album_source(&other.id) == Some(source)
                && other.root == release.root
                && other.title == release.title
                && other.kind == release.kind
        })
        .count()
        == 1;
    if !unique {
        return None;
    }
    let candidates: Vec<_> = tracks
        .iter()
        .filter(|track| {
            track.source == source
                && track.root == release.root
                && track.album.as_ref() == Some(&release.title)
                && track.release_type == release.kind
        })
        .cloned()
        .collect();
    (candidates.len() as u64 == count).then_some(candidates)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reference(id: &str, fingerprint: Option<&str>) -> ReleaseRef {
        ReleaseRef {
            id: id.into(),
            root: "artist".into(),
            title: "Release".into(),
            kind: Some("album".into()),
            fingerprint: fingerprint.map(str::to_owned),
            track_count: Some(1),
            verified: fingerprint.is_some(),
        }
    }

    fn track() -> TrackChoice {
        TrackChoice {
            id: "mc-t-1".into(),
            root: "artist".into(),
            title: "Track".into(),
            album: Some("Release".into()),
            release_type: Some("album".into()),
            artists: vec!["Artist".into()],
            duration_ms: 120_000,
            source: SourceId::Monochrome,
        }
    }

    fn artist() -> DiscoveryArtist {
        DiscoveryArtist {
            id: "artist".into(),
            name: "Artist".into(),
            artwork: None,
            release_count: None,
        }
    }

    #[test]
    fn legacy_tracks_can_only_be_reused_with_unique_membership_and_confirmed_size() {
        let mut old = Index::new("artist".into(), vec![], false);
        old.albums.push(reference("mc-a-1", None));
        old.tracks.push(track());
        old.next_album = 1;
        let mut refreshed = old.clone().renew(vec![artist()], false);
        refreshed.albums.push(reference("mc-a-1", Some("fresh")));
        refreshed.next_group = 1;
        refreshed.finish_listing();
        assert!(refreshed.done());
        assert_eq!(refreshed.release_tracks["mc-a-1"].len(), 1);
        old.albums.push(reference("mc-a-2", None));
        old.next_album = 2;
        let mut ambiguous = old.renew(vec![artist()], false);
        ambiguous.albums.push(reference("mc-a-1", Some("fresh")));
        ambiguous.next_group = 1;
        ambiguous.finish_listing();
        assert!(!ambiguous.done());
        assert!(ambiguous.release_tracks.is_empty());
    }

    #[test]
    fn failed_refresh_preserves_old_index_and_retries_incomplete_releases() {
        let mut old = Index::new("artist".into(), vec![], false);
        old.albums.push(reference("mc-a-1", Some("a")));
        old.release_tracks.insert("mc-a-1".into(), vec![track()]);
        old.next_album = 1;
        let mut offline = old.clone().renew(vec![], true);
        offline.finish_listing();
        assert!(offline.done() && offline.partial);
        assert_eq!(offline.release_tracks["mc-a-1"].len(), 1);
        let mut changed = old.renew(vec![artist()], false);
        changed.albums.push(reference("mc-a-1", Some("b")));
        changed.next_group = 1;
        changed.finish_listing();
        assert!(!changed.done());
        let release = changed.albums[0].clone();
        changed.store_release(&release, vec![], true);
        changed.next_album += 1;
        assert!(changed.done() && changed.partial);
        assert!(!changed.albums[0].verified);
        assert_eq!(changed.release_tracks["mc-a-1"].len(), 1);
        let mut retry = changed.renew(vec![artist()], false);
        retry.albums.push(reference("mc-a-1", Some("b")));
        retry.next_group = 1;
        retry.finish_listing();
        assert!(!retry.done());
    }
}

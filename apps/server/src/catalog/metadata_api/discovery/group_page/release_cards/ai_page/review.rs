use super::*;

fn requires_full_tracklist(pair: Pair<'_>, profiles: &BTreeMap<&str, &str>) -> bool {
    let (a, b, _, _) = pair;
    let guest = |album: &DiscoveryAlbum| {
        profiles.get(album.id.as_str()).is_some_and(|profile| {
            !album
                .artist
                .as_ref()
                .is_some_and(|artist| artist.id == *profile)
        })
    };
    guest(a)
        || guest(b)
        || display_key(a)
            .zip(display_key(b))
            .is_some_and(|((_, x, _), (_, y, _))| {
                (x - y).whole_days().abs() > 7 || x.year() != y.year()
            })
}

/// An unavailable detailed list is not a negative vote. If both lists are
/// present, a concrete conflicting recording/version/duration is a veto.
async fn accepts_card(
    catalog: &Catalog,
    cache: &RequestCache,
    pair: Pair<'_>,
    profiles: &BTreeMap<&str, &str>,
    focused: bool,
    deadline: tokio::time::Instant,
) -> bool {
    let (a, b, _, _) = pair;
    let Some((&left_profile, &right_profile)) =
        profiles.get(a.id.as_str()).zip(profiles.get(b.id.as_str()))
    else {
        return false;
    };
    let guest = |album: &DiscoveryAlbum, profile: &str| {
        !album
            .artist
            .as_ref()
            .is_some_and(|artist| artist.id == profile)
    };
    let left_guest = guest(a, left_profile);
    let right_guest = guest(b, right_profile);
    let requires_tracklist = focused || requires_full_tracklist(pair, profiles);
    let load = async {
        let (Some(left), Some(right)) = (a.artist.as_ref(), b.artist.as_ref()) else {
            return false;
        };
        let (x, y) = tokio::join!(
            async {
                if left_guest {
                    if let Some(release) =
                        cache.credited_release(catalog, left_profile, &a.id).await
                    {
                        return Some(release);
                    }
                }
                cache.observed_release(catalog, left, &a.id).await
            },
            async {
                if right_guest {
                    if let Some(release) =
                        cache.credited_release(catalog, right_profile, &b.id).await
                    {
                        return Some(release);
                    }
                }
                cache.observed_release(catalog, right, &b.id).await
            }
        );
        let (Some(x), Some(y)) = (x, y) else {
            if requires_tracklist {
                log_pair(pair, "required_tracklist_unavailable");
                return false;
            }
            log_pair(pair, "model_accepted_card_tracklist_unavailable");
            return true;
        };
        if crate::metadata::debug_enabled() {
            for (l, r) in x
                .tracks
                .iter()
                .zip(&y.tracks)
                .filter(|(l, r)| l.duration_ms.abs_diff(r.duration_ms) > 1_500)
                .take(5)
            {
                eprintln!("ai album-page: track duration left_album={:?} left_track={:?} left_ms={} right_album={:?} right_track={:?} right_ms={} delta_ms={} limit_ms={}",
                    a.title, l.title, l.duration_ms, b.title, r.title, r.duration_ms,
                    l.duration_ms.abs_diff(r.duration_ms), ai_review::SEMANTIC_DURATION_TOLERANCE_MS);
            }
        }
        if let Some(reason) = ai_review::semantic_rejection_with_regional_date(
            &x,
            &y,
            &left.name,
            &right.name,
            embedded_title(&a.title, &b.title),
        ) {
            log_pair(pair, &format!("rejected={reason}"));
            return false;
        }
        log_pair(
            pair,
            if ai_review::strong_track_list(&x, &y) {
                "model_accepted_and_strong_tracklist"
            } else {
                "model_accepted_and_tracklist_checked"
            },
        );
        true
    };
    match tokio::time::timeout_at(deadline, load).await {
        Ok(allowed) => allowed,
        Err(_) => {
            if requires_tracklist {
                log_pair(pair, "required_tracklist_metadata_deadline");
                false
            } else {
                log_pair(pair, "model_accepted_card_metadata_deadline");
                true
            }
        }
    }
}

fn log_pair((a, b, left, right): Pair<'_>, outcome: &str) {
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai album-page: left={left:?} id={} title={:?} date={:?} right={right:?} id={} title={:?} date={:?} outcome={outcome}",
            a.id, a.title, a.release_date, b.id, b.title, b.release_date
        );
    }
}

#[derive(Default)]
pub(in crate::catalog::metadata_api::discovery) struct Review {
    pub(in crate::catalog::metadata_api::discovery) reviewed: HashSet<(String, String)>,
    pub(in crate::catalog::metadata_api::discovery) accepted: Vec<(String, String)>,
}

pub(in crate::catalog::metadata_api::discovery) fn pair_key(a: &str, b: &str) -> (String, String) {
    if a < b {
        (a.into(), b.into())
    } else {
        (b.into(), a.into())
    }
}

pub(super) async fn run(
    catalog: &Catalog,
    settings: &crate::ai::Settings,
    mut candidates: Vec<Pair<'_>>,
    profiles: &BTreeMap<&str, &str>,
    cache: &RequestCache,
    tracks: &[crate::metadata::deezer::DiscoveryTrack],
    search_deadline: Option<tokio::time::Instant>,
) -> Review {
    let search = search_deadline.is_some();
    // Search shares its deadline with provider and artist lookup; reserve
    // time for the mandatory full tracklists after the model has voted.
    let model_deadline = search_deadline.map(|deadline| deadline - Duration::from_secs(5));
    let total = candidates.len();
    candidates.truncate(PAIR_LIMIT);
    if crate::metadata::debug_enabled() {
        eprintln!(
            "ai album-card: scope={} candidates={} submitted={}",
            if search { "search" } else { "artist" },
            total,
            candidates.len()
        );
    }
    let reviews: Vec<_> = candidates.iter().map(|(a, b, _, _)| (*a, *b)).collect();
    let call = crate::ai::decisions::album_page(&catalog.database, settings, &reviews, tracks);
    let decision = match model_deadline {
        Some(deadline) if deadline <= tokio::time::Instant::now() => None,
        Some(deadline) => tokio::time::timeout_at(deadline, call).await.ok().flatten(),
        None => call.await,
    };
    let Some(mut yes) = decision else {
        return Review::default();
    };
    let reviewed = candidates
        .iter()
        .map(|(a, b, _, _)| pair_key(&a.id, &b.id))
        .collect();
    let selected_indices: HashSet<_> = yes.iter().copied().collect();
    let mut occupied = std::collections::BTreeSet::new();
    for &index in &yes {
        let (a, b, sa, sb) = candidates[index];
        occupied.insert((a.id.as_str(), sb));
        occupied.insert((b.id.as_str(), sa));
    }
    let focused: Vec<_> = candidates
        .iter()
        .enumerate()
        .filter(|(i, (a, b, sa, sb))| {
            !selected_indices.contains(i)
                && !occupied.contains(&(a.id.as_str(), *sb))
                && !occupied.contains(&(b.id.as_str(), *sa))
                && (search_cards::label(&a.title) == search_cards::label(&b.title)
                    || embedded_title(&a.title, &b.title))
        })
        .map(|(i, _)| i)
        .take(8)
        .collect();
    let mut focused_accepted = HashSet::new();
    if !focused.is_empty() {
        let retry: Vec<_> = focused
            .iter()
            .map(|&i| {
                let (a, b, _, _) = candidates[i];
                (a, b)
            })
            .collect();
        let focused_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        let focused_deadline =
            model_deadline.map_or(focused_deadline, |deadline| deadline.min(focused_deadline));
        if let Ok(Some(accepted)) = tokio::time::timeout_at(
            focused_deadline,
            crate::ai::decisions::album_page_focused(&catalog.database, settings, &retry, tracks),
        )
        .await
        {
            for index in accepted {
                let original = focused[index];
                focused_accepted.insert(original);
                yes.push(original);
                log_pair(candidates[original], "model_selected_on_focused_review");
            }
        }
    }
    let selected_indices: HashSet<_> = yes.iter().copied().collect();
    for (index, &pair) in candidates.iter().enumerate() {
        log_pair(
            pair,
            if selected_indices.contains(&index) {
                "model_selected"
            } else {
                "model_not_selected"
            },
        );
    }
    let accepted: Vec<_> = yes
        .into_iter()
        .map(|i| (candidates[i], focused_accepted.contains(&i)))
        .collect();
    if crate::metadata::debug_enabled() {
        eprintln!("ai album-page: model_accepted={}", accepted.len());
    }
    let mut counts = BTreeMap::new();
    for ((a, b, sa, sb), _) in &accepted {
        *counts.entry((&a.id, *sb)).or_insert(0usize) += 1;
        *counts.entry((&b.id, *sa)).or_insert(0usize) += 1;
    }
    let mut selected: Vec<_> = accepted
        .into_iter()
        .filter(|((a, b, sa, sb), _)| counts[&(&a.id, *sb)] == 1 && counts[&(&b.id, *sa)] == 1)
        .collect();
    selected.sort_by_key(|(pair, focused)| !(*focused || requires_full_tracklist(*pair, profiles)));
    if crate::metadata::debug_enabled() {
        eprintln!("ai album-page: structurally_selected={}", selected.len());
    }
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let deadline = search_deadline.map_or(deadline, |limit| limit.min(deadline));
    let checked = collect(selected.iter().map(|&(pair, focused)| async move {
        accepts_card(catalog, cache, pair, profiles, focused || search, deadline).await
    }))
    .await;
    let accepted = selected
        .into_iter()
        .zip(checked)
        .filter(|(_, ok)| *ok)
        .map(|(((a, b, _, _), _), _)| (a.id.clone(), b.id.clone()))
        .collect();
    Review { reviewed, accepted }
}

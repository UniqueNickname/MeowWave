//! Exhaustive artist analysis must compare primary and guest releases as one
//! pool. Track-derived cards may omit their edition type or full date; those
//! fields are candidate hints, not a reason to skip a full edition check.
use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::artist_evidence::{ai_review, localized, search_cards, Release};
use crate::catalog::artwork::discovery::release_cover;
use crate::metadata::deezer::DiscoveryTrack;

const MAX_PAIRS: usize = 512;

type Card<'a> = (&'a DiscoveryAlbum, &'a str, SourceId);

fn primary((album, profile, _): Card<'_>) -> bool {
    album
        .artist
        .as_ref()
        .is_some_and(|artist| artist.id == profile)
}

fn day(value: Option<&str>) -> Option<time::Date> {
    time::Date::parse(value?, &time::format_description::well_known::Iso8601::DATE).ok()
}

fn candidate(a: &DiscoveryAlbum, b: &DiscoveryAlbum) -> bool {
    if !ai_review::card_versions_compatible(&a.title, &b.title) {
        return false;
    }
    let same_title = search_cards::label(&a.title) == search_cards::label(&b.title);
    let translated =
        search_cards::japanese_or_chinese(&a.title) != search_cards::japanese_or_chinese(&b.title);
    if let Some((x, y)) = day(a.release_date.as_deref()).zip(day(b.release_date.as_deref())) {
        return (x - y).whole_days().abs() <= 7 && (same_title || translated || x == y);
    }
    let years = a
        .release_date
        .as_deref()
        .and_then(|d| d.get(..4))
        .zip(b.release_date.as_deref().and_then(|d| d.get(..4)));
    if years.is_some_and(|(x, y)| x != y) {
        return false;
    }
    same_title
        || (translated
            && (years.is_some()
                || a.import_track_count
                    .zip(b.import_track_count)
                    .is_some_and(|(x, y)| x == y && x >= 5)))
}

fn plan<'a>(
    albums: &'a [(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    tracks: &[DiscoveryTrack],
) -> Vec<(Card<'a>, Card<'a>)> {
    let mut seen = HashSet::new();
    let cards: Vec<_> = albums
        .iter()
        .filter_map(|(album, profile)| {
            let source = groups::artist_source(profile)?;
            (enabled.contains(profile.as_str())
                && page_credit(album, profile, tracks)
                && seen.insert(album.id.as_str()))
            .then_some((album, profile.as_str(), source))
        })
        .collect();
    let mut sources = BTreeMap::<&str, std::collections::BTreeSet<SourceId>>::new();
    for (id, root) in known {
        if let Some(source) = saved::album_source(id) {
            sources.entry(root).or_default().insert(source);
        }
    }
    let component = |id: &str| known.get(id).and_then(|root| sources.get(root.as_str()));
    let mut pairs = Vec::new();
    for (i, &a) in cards.iter().enumerate() {
        for &b in &cards[i + 1..] {
            if a.2 == b.2 || (primary(a) && primary(b)) || !candidate(a.0, b.0) {
                continue;
            }
            let (left, right) = (component(&a.0.id), component(&b.0.id));
            if left.is_some_and(|s| s.contains(&b.2))
                || right.is_some_and(|s| s.contains(&a.2))
                || left.zip(right).is_some_and(|(x, y)| !x.is_disjoint(y))
            {
                continue;
            }
            pairs.push((a, b));
        }
    }
    pairs.sort_by_key(|(a, b)| {
        (
            search_cards::label(&a.0.title) != search_cards::label(&b.0.title),
            a.0.id.as_str(),
            b.0.id.as_str(),
        )
    });
    pairs
}

async fn evidence(catalog: &Catalog, cache: &RequestCache, card: Card<'_>) -> Option<Release> {
    let (album, profile, _) = card;
    // Reconfirm the exact guest ID among the full release's credits, not just
    // a name or the possibly stale track that nominated the guest card.
    if primary(card) {
        cache.credited_release(catalog, profile, &album.id).await
    } else {
        cache.guest_release(catalog, profile, &album.id).await
    }
}

fn comparable(a: &mut Release, b: &mut Release) -> bool {
    // Missing or generic storefront kind is not a contradictory edition. For a multi-track album
    // only, normalize it for comparison, never rewrite the source metadata.
    let unknown = |r: &Release| matches!(r.kind.as_str(), "" | "unknown" | "other");
    let album = |r: &Release| matches!(r.kind.as_str(), "album" | "ep");
    if a.tracks.len() >= 5 && b.tracks.len() >= 5 {
        if unknown(a) && album(b) {
            a.kind.clone_from(&b.kind);
        }
        if unknown(b) && album(a) {
            b.kind.clone_from(&a.kind);
        }
    }
    ai_review::semantic_rejection_with_regional_date(a, b, "", "", false).is_none()
}

// Stores can reverse the lead and guest on a collaborative single.
fn shared_single_credit(a: &Release, b: &Release) -> bool {
    let ([x], [y]) = (a.tracks.as_slice(), b.tracks.as_slice()) else {
        return false;
    };
    let label = search_cards::label;
    a.kind == "single"
        && b.kind == "single"
        && a.date.is_some()
        && a.date == b.date
        && label(&a.title) == label(&b.title)
        && label(&x.title) == label(&y.title)
        && x.duration_ms.abs_diff(y.duration_ms) <= 1000
        && x.credits.iter().any(|left| {
            let name = label(left);
            !name.is_empty() && y.credits.iter().any(|right| label(right) == name)
        })
}

async fn confirm(
    catalog: &Catalog,
    cache: &RequestCache,
    a: Card<'_>,
    b: Card<'_>,
) -> Option<bool> {
    let (x, y) = tokio::join!(evidence(catalog, cache, a), evidence(catalog, cache, b));
    let (mut x, mut y) = (x?, y?);
    if !comparable(&mut x, &mut y) {
        return Some(false);
    }
    // Exact, distinct ordered titles, credits, durations, dates and version
    // markers can prove the same release without artwork or a model vote.
    let strict = search_cards::compare(&x, &y);
    if strict == Some(search_cards::Match::Confirmed) {
        return Some(true);
    }
    if matches!(
        localized::assess(&x, &y),
        Some(localized::Confirmation::Barcode)
    ) {
        return Some(true);
    }
    // Different title scripts/lead credits are allowed only with independent
    // strong track-list evidence AND matching cover (or the stricter existing
    // localized comparator). Mere artwork equality cannot merge editions.
    let independently_matched = strict == Some(search_cards::Match::CoverRequired)
        || ai_review::strong_track_list(&x, &y)
        || matches!(
            localized::assess(&x, &y),
            Some(localized::Confirmation::CoverRequired)
        );
    // Fully translated track titles and differently rendered credits need a
    // model decision in addition to the complete timing fingerprint and cover.
    let semantic_candidate = x.tracks.len() >= 5
        && x.date == y.date
        && (search_cards::label(&x.title) == search_cards::label(&y.title)
            || search_cards::japanese_or_chinese(&x.title)
                != search_cards::japanese_or_chinese(&y.title))
        && x.tracks
            .iter()
            .map(|t| t.duration_ms / 1000)
            .collect::<HashSet<_>>()
            .len()
            >= 4
        && x.tracks
            .iter()
            .zip(&y.tracks)
            .all(|(l, r)| l.duration_ms.abs_diff(r.duration_ms) <= 1000);
    if !independently_matched && !semantic_candidate && !shared_single_credit(&x, &y) {
        return Some(false);
    }
    let (left, right) = tokio::join!(
        async { release_cover::read(catalog, a.2, a.0.artwork.as_deref()?).await },
        async { release_cover::read(catalog, b.2, b.0.artwork.as_deref()?).await },
    );
    if !left?.matches(&right?) {
        return Some(false);
    }
    if independently_matched {
        return Some(true);
    }
    let settings = catalog.ai_settings().await?;
    crate::ai::decisions::album(&catalog.database, &settings, a.0, b.0, &x, &y).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::artist_evidence::Track;

    #[test]
    fn berserk_with_reversed_leads_can_reach_cover_and_model_review() {
        let mut mono = Release {
            title: "БЕРСЕРК".into(),
            kind: "single".into(),
            date: Some("2022-08-12".into()),
            standard_id: None,
            tracks: vec![Track {
                title: "БЕРСЕРК".into(),
                position: (1, 1),
                duration_ms: 204247,
                credits: vec!["ТЕППО".into(), "Лжедмитрий IV".into()],
                isrc: None,
            }],
        };
        let mut deezer = mono.clone();
        deezer.tracks[0].duration_ms = 204000;
        deezer.tracks[0].credits.remove(0);
        assert!(comparable(&mut mono, &mut deezer));
        assert!(shared_single_credit(&mono, &deezer));
        assert!(shared_single_credit(&deezer, &mono));
        deezer.tracks[0].credits = vec!["Другой артист".into()];
        assert!(!shared_single_credit(&mono, &deezer));
        deezer.tracks[0].credits = mono.tracks[0].credits.clone();
        deezer.tracks[0].duration_ms += 2000;
        assert!(!shared_single_credit(&mono, &deezer));
    }
}

pub(super) async fn verify(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    enabled: &HashSet<&str>,
    known: &BTreeMap<String, String>,
    tracks: &[DiscoveryTrack],
    cache: &RequestCache,
    deadline: tokio::time::Instant,
) -> (Vec<saved::Pair>, bool) {
    let mut planned = plan(albums, enabled, known, tracks);
    let mut partial = planned.len() > MAX_PAIRS;
    planned.truncate(MAX_PAIRS);
    let results = collect(planned.into_iter().map(|(a, b)| async move {
        let verified = tokio::time::timeout_at(deadline, confirm(catalog, cache, a, b))
            .await
            .ok()
            .flatten();
        (a, b, verified)
    }))
    .await;
    let mut slots = BTreeMap::new();
    for (a, b, verified) in &results {
        partial |= verified.is_none();
        if *verified == Some(true) {
            *slots.entry((a.0.id.as_str(), b.2)).or_insert(0usize) += 1;
            *slots.entry((b.0.id.as_str(), a.2)).or_insert(0usize) += 1;
        }
    }
    let pairs = results
        .into_iter()
        .filter(|&(a, b, verified)| {
            verified == Some(true)
                && slots[&(a.0.id.as_str(), b.2)] == 1
                && slots[&(b.0.id.as_str(), a.2)] == 1
        })
        .map(|(a, b, _)| (a.0.id.clone(), b.0.id.clone()))
        .collect();
    (pairs, partial)
}

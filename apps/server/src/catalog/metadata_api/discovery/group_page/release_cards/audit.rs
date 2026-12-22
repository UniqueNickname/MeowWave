//! Only an enabled assistant audits ambiguous automatic aliases; missing
//! metadata is never a reason to undo a previous positive decision.
use super::super::super::artist_groups::proof::{collect, RequestCache};
use super::*;
use crate::catalog::artist_evidence::search_cards::label;

fn no_shared_title(a: &str, b: &str) -> bool {
    let a = label(a);
    let b = label(b);
    a != b
        && !a
            .split_whitespace()
            .filter(|word| word.chars().count() >= 4)
            .any(|word| b.split_whitespace().any(|other| other == word))
}

pub(in crate::catalog::metadata_api::discovery::group_page) async fn contradicted(
    catalog: &Catalog,
    albums: &[(DiscoveryAlbum, String)],
    sources: &Sources<'_>,
    decisions: &[saved::Decision],
) -> Vec<saved::Pair> {
    let Some(settings) = catalog.ai_settings().await else {
        return vec![];
    };
    let enabled: HashSet<_> = sources
        .iter()
        .filter(|(disabled, _, _, _)| !disabled)
        .map(|(_, _, _, id)| id.as_str())
        .collect();
    let by_id: BTreeMap<_, _> = albums
        .iter()
        .filter(|(_, profile)| enabled.contains(profile.as_str()))
        .map(|(album, profile)| (album.id.as_str(), (album, profile.as_str())))
        .collect();
    let mut candidates: Vec<_> = decisions
        .iter()
        .filter(|d| d.active && d.revision == 0)
        .filter_map(|d| {
            let &(a, ap) = by_id.get(d.first_release_id.as_str())?;
            let &(b, bp) = by_id.get(d.second_release_id.as_str())?;
            if !no_shared_title(&a.title, &b.title) {
                return None;
            }
            Some((a, ap, b, bp))
        })
        .collect();
    candidates.sort_by_key(|(a, _, b, _)| {
        std::cmp::Reverse(a.release_date.as_deref().max(b.release_date.as_deref()))
    });
    let Some(now) = crate::auth::now_ms() else {
        return vec![];
    };
    let mut pending = Vec::new();
    for (a, ap, b, bp) in candidates {
        let key = crate::ai::cache_key(
            &settings,
            "automatic-release-audit",
            "complete-track-count-v1",
            &serde_json::json!([a.id, a.title, a.release_date, b.id, b.title, b.release_date]),
        );
        if crate::ai::cache::get::<bool>(&catalog.database, &key, now).await == Some(true) {
            continue;
        }
        pending.push((a, ap, b, bp, key));
        if pending.len() == 12 {
            break;
        }
    }
    let cache = RequestCache::for_release_cards();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    collect(pending.into_iter().map(|(a,ap,b,bp,key)| {
        let cache = &cache;
        async move {
            let (x,y) = tokio::time::timeout_at(deadline, async {
                tokio::join!(cache.credited_release(catalog,ap,&a.id),cache.credited_release(catalog,bp,&b.id))
            }).await.ok()?;
            let (x,y) = (x?,y?);
            if x.tracks.is_empty() || y.tracks.is_empty() {
                return None;
            }
            if x.tracks.len() == y.tracks.len() {
                crate::ai::cache::put(&catalog.database, &key, &serde_json::json!(true), now).await;
                return None;
            }
            if crate::metadata::debug_enabled() {
                eprintln!("Artist release audit: left={} {:?} tracks={} right={} {:?} tracks={} disproved",
                    a.id,a.title,x.tracks.len(),b.id,b.title,y.tracks.len());
            }
            Some((a.id.clone(),b.id.clone()))
        }
    })).await.into_iter().flatten().collect()
}

#[test]
fn conflicting_translated_titles_are_candidates_not_proof() {
    assert!(no_shared_title(
        "Stars of Lyra+",
        "星布谷地-居谷地，见繁星：PV原声集"
    ));
    assert!(!no_shared_title("Triple Threat", "绝区零-Triple Threat"));
    assert!(!no_shared_title(
        "Flares of the Blazing Sun",
        "崩坏星穹铁道-耀斑 Flares of the Blazing Sun"
    ));
}

//! Conservative matching: descriptive similarity is never identity proof.
use super::Recording;
use crate::catalog::search_key;
use uuid::Uuid;

#[derive(Debug)]
pub struct Evidence<'a> {
    pub title: &'a str,
    pub artists: &'a [String],
    pub duration_ms: Option<u64>,
    pub version: Option<&'a str>,
    /// Only pass an independently verified MBID, never a user assertion.
    pub verified_mbid: Option<Uuid>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Match {
    Verified { mbid: Uuid, score: f64 },
    Review { mbid: Uuid, score: f64 },
    Unmatched,
}

const MARKERS: &[&str] = &[
    "live",
    "acoustic",
    "remix",
    "cover",
    "instrumental",
    "off vocal",
    "karaoke",
    "radio edit",
    "alternate",
    "alternate take",
    "nightcore",
    "sped up",
    "slowed",
    "edit",
    "demo",
    "remaster",
];

fn markers(title: &str, version: &str) -> Vec<&'static str> {
    let text = search_key(&format!("{title} {version}")).replace("offvocal", "off vocal");
    let words = format!(
        " {} ",
        text.replace(|c: char| !c.is_alphanumeric() && !c.is_whitespace(), " ")
    );
    let tokens = words.split_whitespace().collect::<Vec<_>>();
    MARKERS
        .iter()
        .copied()
        .filter(|marker| {
            tokens
                .windows(marker.split_whitespace().count())
                .any(|part| part.iter().copied().eq(marker.split_whitespace()))
        })
        .collect()
}

pub(crate) fn title_key(title: &str) -> String {
    let mut key = search_key(title);
    for suffix in [
        "(official video)",
        "(official audio)",
        "(lyrics)",
        "[official video]",
        "[official audio]",
        "[lyrics]",
    ] {
        if let Some(base) = key.strip_suffix(suffix) {
            key = base.trim().to_owned();
        }
    }
    key
}

/// An authoritative refresh may fill gaps, but an explicit version or
/// duration conflict does not become safe simply because a provider reused an ID.
pub(crate) fn compatible_refresh(
    title: &str,
    version: &str,
    length: Option<i64>,
    value: &Recording,
) -> bool {
    markers(title, version) == markers(&value.title, &value.disambiguation)
        && !length
            .and_then(|ms| u64::try_from(ms).ok())
            .zip(value.length)
            .is_some_and(|(a, b)| {
                a > 0 && b > 0 && a.abs_diff(b) > 3000u64.max(a.max(b).saturating_mul(3) / 100)
            })
}

pub(crate) fn score(evidence: &Evidence<'_>, candidate: &Recording) -> Option<f64> {
    if evidence.artists.is_empty() || candidate.artist_credit.is_empty() {
        return None;
    }
    if markers(evidence.title, evidence.version.unwrap_or(""))
        != markers(&candidate.title, &candidate.disambiguation)
    {
        return None;
    }
    let title = title_key(evidence.title);
    if title.is_empty() || title != title_key(&candidate.title) {
        return None;
    }
    // Ordered credits; do not equate unrelated artists on fuzzy names.
    if evidence.artists.len() != candidate.artist_credit.len()
        || !evidence
            .artists
            .iter()
            .zip(&candidate.artist_credit)
            .all(|(given, credit)| {
                let key = search_key(given);
                !key.is_empty()
                    && (key == search_key(&credit.name)
                        || key == search_key(&credit.artist.name)
                        || credit
                            .artist
                            .aliases
                            .iter()
                            .any(|alias| key == search_key(&alias.name)))
            })
    {
        return None;
    }
    let duration = match (evidence.duration_ms, candidate.length) {
        (Some(a), Some(b)) if a > 0 && b > 0 => {
            if a.abs_diff(b) > 3000u64.max(a.max(b).saturating_mul(3) / 100) {
                return None;
            }
            Some(1.0)
        }
        _ => None,
    };
    let identity = evidence
        .verified_mbid
        .map(|id| if id == candidate.id { 1.0 } else { 0.0 });
    if identity == Some(0.0) {
        return None;
    }
    let mut weighted = 0.60;
    let mut weights = 0.60;
    if let Some(duration) = duration {
        weighted += 0.10 * duration;
        weights += 0.10;
    }
    if let Some(identity) = identity {
        weighted += 0.30 * identity;
        weights += 0.30;
    }
    // Descriptive-only evidence is always capped below the automatic threshold.
    let value: f64 = weighted / weights;
    Some(if identity.is_some() {
        value
    } else {
        value.min(0.90)
    })
}

pub fn resolve(evidence: &Evidence<'_>, candidates: &[Recording]) -> Match {
    let mut ranked: Vec<_> = candidates
        .iter()
        .filter_map(|candidate| score(evidence, candidate).map(|score| (candidate.id, score)))
        .collect();
    ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
    ranked.dedup_by_key(|entry| entry.0);
    let Some(&(mbid, score)) = ranked.first() else {
        return Match::Unmatched;
    };
    let gap = ranked.get(1).map_or(1.0, |other| score - other.1);
    if evidence.verified_mbid == Some(mbid) && score >= 0.93 && gap >= 0.08 {
        Match::Verified { mbid, score }
    } else if score >= 0.65 {
        Match::Review { mbid, score }
    } else {
        Match::Unmatched
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn candidate(title: &str, length: u64) -> Recording {
        serde_json::from_value(serde_json::json!({
            "id": Uuid::new_v4(), "title": title, "length": length,
            "artist-credit": [{"name":"Artist","artist":{"id":Uuid::new_v4(),"name":"Artist"}}]
        }))
        .unwrap()
    }

    #[test]
    fn descriptive_match_never_proves_identity_and_version_conflicts_block() {
        let studio = candidate("Song", 180000);
        let live = candidate("Song (Live)", 180000);
        let wrong_length = candidate("Song", 200000);
        let artists = ["Artist".to_owned()];
        let mut evidence = Evidence {
            title: "Song (Official Video)",
            artists: &artists,
            duration_ms: Some(180000),
            version: Some("studio"),
            verified_mbid: None,
        };
        assert!(matches!(
            resolve(&evidence, std::slice::from_ref(&studio)),
            Match::Review { .. }
        ));
        assert_eq!(resolve(&evidence, &[live, wrong_length]), Match::Unmatched);
        evidence.verified_mbid = Some(studio.id);
        assert!(matches!(
            resolve(&evidence, &[studio]),
            Match::Verified { .. }
        ));
    }
}

#[cfg(test)]
mod refresh_tests {
    use super::*;

    #[test]
    fn exact_provider_id_does_not_make_off_vocal_live_or_duration_conflicts_eligible() {
        let record = |title: &str, ms: u64| {
            serde_json::from_value(serde_json::json!({
                "id":Uuid::nil(),"title":title,"length":ms,
            }))
            .unwrap()
        };
        assert!(!compatible_refresh(
            "曲",
            "master",
            Some(180_000),
            &record("曲 (Off-Vocal)", 180_000)
        ));
        assert!(!compatible_refresh(
            "曲",
            "master",
            Some(180_000),
            &record("曲 (Live)", 180_000)
        ));
        assert!(!compatible_refresh(
            "曲",
            "master",
            Some(180_000),
            &record("曲", 190_000)
        ));
        assert!(compatible_refresh(
            "曲 (Off Vocal)",
            "off_vocal",
            Some(180_000),
            &record("曲 (Off-Vocal)", 181_000)
        ));
    }
}

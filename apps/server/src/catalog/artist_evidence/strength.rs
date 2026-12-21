use super::*;

/// The shape of already verified evidence, not a score based on names.
pub(crate) fn has_full_album(a: &[Release], b: &[Release]) -> bool {
    a.iter().any(|left| {
        left.tracks.len() >= 5
            && b.iter().any(|right| {
                signature(left, right).is_some()
                    || comparable_editions(left, right).is_some()
                    || deluxe_overlap(left, right)
            })
    })
}

// A second album must corroborate independently, not be a repackaging of
// the same recordings. The caller supplies matched, observed release pairs.
pub(crate) fn independent_full_albums(left: &[Release], right: &[Release]) -> bool {
    let mut observed = Vec::<(String, HashSet<String>)>::new();
    for (a, b) in left.iter().zip(right) {
        if a.tracks.len() < 5 || (signature(a, b).is_none() && comparable_editions(a, b).is_none())
        {
            continue;
        }
        let name = family_label(&a.title);
        let recordings: HashSet<_> = a.tracks.iter().map(|t| version_label(&t.title)).collect();
        if recordings.len() < 5 {
            continue;
        }
        if observed
            .iter()
            .any(|(other, tracks)| name != *other && recordings.is_disjoint(tracks))
        {
            return true;
        }
        observed.push((name, recordings));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn release(title: &str, prefix: &str) -> Release {
        Release {
            title: title.into(),
            kind: "album".into(),
            date: Some("2025-04-10".into()),
            standard_id: None,
            tracks: (1..=5)
                .map(|index| Track {
                    title: format!("{prefix} {index}"),
                    position: (1, index),
                    duration_ms: 180_000,
                    credits: vec!["Test Artist".into()],
                    isrc: None,
                })
                .collect(),
        }
    }

    #[test]
    fn counts_only_nonoverlapping_complete_album_matches() {
        let a = release("First Album", "One");
        let b = release("Second Album", "Two");
        let reuse = release("First Album Retitled", "One");
        let mut truncated = b.clone();
        truncated.tracks.pop();
        assert!(independent_full_albums(
            &[a.clone(), b.clone()],
            &[a.clone(), b.clone()]
        ));
        assert!(!independent_full_albums(
            &[a.clone(), reuse.clone()],
            &[a.clone(), reuse]
        ));
        assert!(!independent_full_albums(&[a.clone(), b], &[a, truncated]));
    }
}

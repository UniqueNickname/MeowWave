use super::*;
use search_cards::{label, version_input, MAX_TRACKS};

/// The caller must establish a common primary artist and matching artwork.
/// The model cannot override a known edition, track or version conflict.
pub(crate) fn eligible(a: &Release, b: &Release, left_artist: &str, right_artist: &str) -> bool {
    let n = a.tracks.len();
    let day = |r: &Release| {
        time::Date::parse(
            r.date.as_deref()?,
            &time::format_description::well_known::Iso8601::DATE,
        )
        .ok()
    };
    let kinds = (a.kind.as_str(), b.kind.as_str());
    let same_kind = kinds.0 == kinds.1 && matches!(kinds.0, "album" | "single" | "ep");
    let kind_variant = (n >= 2 && matches!(kinds, ("single", "ep") | ("ep", "single")))
        || (n >= 5 && matches!(kinds, ("album", "ep") | ("ep", "album")));
    if !(1..=MAX_TRACKS).contains(&n)
        || n != b.tracks.len()
        || !day(a)
            .zip(day(b))
            .is_some_and(|(x, y)| (x - y).whole_days().abs() <= 1)
        || label(&a.title).is_empty()
        || label(&b.title).is_empty()
        || !(same_kind || kind_variant)
        || localized::version_markers(&version_input(&a.title))
            .ne(localized::version_markers(&version_input(&b.title)))
        || a.standard_id
            .as_deref()
            .and_then(gtin)
            .zip(b.standard_id.as_deref().and_then(gtin))
            .is_some_and(|(x, y)| x != y)
    {
        return false;
    }
    let mut previous = (0, 0);
    a.tracks.iter().zip(&b.tracks).all(|(x, y)| {
        let mut alias = y.clone();
        // Only the already-proved primary profile can supply a translated
        // credit alias. Different guest credits cannot be voted away.
        if x.credits
            .first()
            .is_some_and(|v| !label(left_artist).is_empty() && label(v) == label(left_artist))
            && alias
                .credits
                .first()
                .is_some_and(|v| !label(right_artist).is_empty() && label(v) == label(right_artist))
        {
            alias.credits[0].clone_from(&x.credits[0]);
        }
        let valid = x.position > previous
            && x.position == y.position
            && x.position.0 > 0
            && x.position.1 > 0
            && x.duration_ms > 0
            && y.duration_ms > 0
            && x.duration_ms.abs_diff(y.duration_ms) <= 1000
            && !label(&x.title).is_empty()
            && !label(&y.title).is_empty()
            && compatible_credits(x, &alias)
            && localized::version_markers(&x.title).eq(localized::version_markers(&y.title))
            && !x
                .isrc
                .as_deref()
                .filter(|s| valid_isrc(s))
                .zip(y.isrc.as_deref().filter(|s| valid_isrc(s)))
                .is_some_and(|(x, y)| x != y);
        previous = x.position;
        valid
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    fn single(title: &str, credit: &str) -> Release {
        Release {
            title: title.into(),
            kind: "single".into(),
            date: Some("2026-09-09".into()),
            standard_id: None,
            tracks: vec![Track {
                title: title.into(),
                position: (1, 1),
                duration_ms: 180_000,
                credits: vec![credit.into()],
                isrc: None,
            }],
        }
    }
    #[test]
    fn translated_single_is_eligible_but_wrong_version_credit_or_edition_is_not() {
        let a = single("Reimei Compass", "Mori Calliope");
        let mut b = single("黎明Compass", "森カリオペ");
        b.date = Some("2026-09-10".into());
        assert!(eligible(&a, &b, "Mori Calliope", "森カリオペ"));
        assert!(!eligible(&a, &b, "Other artist", "森カリオペ"));
        b.tracks[0].title.push_str(" Remix");
        assert!(!eligible(&a, &b, "Mori Calliope", "森カリオペ"));
        b.tracks[0].title = b.title.clone();
        b.tracks[0].duration_ms += 1001;
        assert!(!eligible(&a, &b, "Mori Calliope", "森カリオペ"));
        b.tracks[0].duration_ms -= 1001;
        b.tracks.push(b.tracks[0].clone());
        assert!(!eligible(&a, &b, "Mori Calliope", "森カリオペ"));
    }
}

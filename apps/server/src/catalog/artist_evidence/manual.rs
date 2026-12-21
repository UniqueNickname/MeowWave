use super::*;

/// Explicit administrator decisions may reconcile translated labels, but they
/// cannot override a known version, track layout or standard-code conflict.
pub(in crate::catalog) fn manually_compatible_editions(a: &Release, b: &Release) -> bool {
    use localized::version_markers;
    let dates = a.date.as_deref().zip(b.date.as_deref());
    let compatible_kind = a.kind == b.kind && matches!(a.kind.as_str(), "album" | "ep" | "single")
        || matches!(
            (a.kind.as_str(), b.kind.as_str()),
            ("single", "ep") | ("ep", "single")
        );
    compatible_kind
        && dates.is_none_or(|(x, y)| close_dates(x, y) || date_matches(x, y))
        && version_markers(&a.title).eq(version_markers(&b.title))
        && a.standard_id
            .as_deref()
            .and_then(gtin)
            .zip(b.standard_id.as_deref().and_then(gtin))
            .is_none_or(|(x, y)| x == y)
        && !a.tracks.is_empty()
        && a.tracks.len() == b.tracks.len()
        && a.tracks.iter().zip(&b.tracks).all(|(x, y)| {
            x.position == y.position
                && x.position.0 > 0
                && x.position.1 > 0
                && x.duration_ms > 0
                && y.duration_ms > 0
                && x.duration_ms.abs_diff(y.duration_ms) <= 2_500
                && compatible_credits(x, y)
                && version_markers(&x.title).eq(version_markers(&y.title))
                && x.isrc
                    .as_deref()
                    .filter(|id| valid_isrc(id))
                    .zip(y.isrc.as_deref().filter(|id| valid_isrc(id)))
                    .is_none_or(|(x, y)| x == y)
        })
}

/// A durable decision remains valid across display translations, but not an
/// explicit current edition/version contradiction on two exact provider cards.
pub(in crate::catalog) fn compatible_card_editions(
    a: &crate::metadata::deezer::DiscoveryAlbum,
    b: &crate::metadata::deezer::DiscoveryAlbum,
) -> bool {
    let kinds = a.release_type.as_deref().zip(b.release_type.as_deref());
    kinds.is_none_or(|(x, y)| {
        x == y
            || matches!(
                (x, y),
                ("single", "ep") | ("ep", "single") | ("album", "ep") | ("ep", "album")
            )
    }) && localized::version_markers(&search_cards::version_input(&a.title)).eq(
        localized::version_markers(&search_cards::version_input(&b.title)),
    )
}

//! Date compatibility checks shared by release-evidence comparisons.
pub(super) fn date_matches(a: &str, b: &str) -> bool {
    fn valid(date: &str) -> bool {
        let pieces: Vec<_> = date.split('-').collect();
        let field = |index: usize, len, min, max| {
            pieces.get(index).is_some_and(|part| {
                part.len() == len
                    && part.bytes().all(|byte| byte.is_ascii_digit())
                    && part.parse::<u16>().is_ok_and(|n| (min..=max).contains(&n))
            })
        };
        pieces.len() <= 3
            && field(0, 4, 1000, 2999)
            && (pieces.len() < 2 || field(1, 2, 1, 12))
            && (pieces.len() < 3 || field(2, 2, 1, 31))
    }
    valid(a) && valid(b) && a.get(..a.len().min(b.len())) == b.get(..a.len().min(b.len()))
}

pub(super) fn close_dates(a: &str, b: &str) -> bool {
    let parse =
        |raw| time::Date::parse(raw, &time::format_description::well_known::Iso8601::DATE).ok();
    date_matches(a, b)
        || parse(a)
            .zip(parse(b))
            .is_some_and(|(a, b)| (a - b).whole_days().abs() <= 1)
}

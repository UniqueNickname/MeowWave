//! Choosing a display title cannot change release identity, route or artwork.
use icu_properties::{props::Script, CodePointMapData};

fn script_rank(title: &str) -> u8 {
    let scripts = CodePointMapData::<Script>::new();
    let mut han = false;
    let mut bopomofo = false;
    let mut has_letters = false;
    for ch in title.chars() {
        match scripts.get(ch) {
            Script::Hiragana | Script::Katakana | Script::Hangul => return 0,
            Script::Han => han = true,
            Script::Bopomofo => bopomofo = true,
            _ => {}
        }
        has_letters |= ch.is_alphabetic();
    }
    // Han by itself is not a language label: it may be written Japanese,
    // Chinese, or Korean. Prefer an unambiguously non-Han alternative, but
    // never discard the provider's Han title when it is the only one known.
    if bopomofo {
        2
    } else if !han && has_letters {
        0
    } else {
        1
    }
}

pub(super) fn prefer_title(current: &mut String, alternative: &str) {
    let rank = |title: &str| (script_rank(title), crate::catalog::search_key(title));
    if (rank(alternative), alternative) < (rank(current), current.as_str()) {
        current.clear();
        current.push_str(alternative);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn chooses_positive_alternatives_in_both_orders_without_guessing_han_language() {
        for (unknown, preferred) in [
            ("午夜游行", "Midnight Parade"),
            ("午夜游行", "ヨフケノパレエド"),
            ("患者A", "Patient A"),
            ("原声音乐", "게임 사운드트랙"),
        ] {
            let mut a = unknown.to_owned();
            prefer_title(&mut a, preferred);
            assert_eq!(a, preferred);
            let mut b = preferred.to_owned();
            prefer_title(&mut b, unknown);
            assert_eq!(b, preferred);
        }
        assert_eq!(script_rank("患者A"), 1);
        assert_eq!(script_rank("午夜游行"), 1);
        let mut unchanged = "患者A".to_owned();
        prefer_title(&mut unchanged, "患者A");
        assert_eq!(unchanged, "患者A");
    }
}

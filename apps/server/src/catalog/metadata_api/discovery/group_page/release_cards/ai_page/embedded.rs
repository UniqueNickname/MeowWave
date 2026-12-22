use crate::catalog::artist_evidence::search_cards;

/// A Latin title embedded as complete words in a localized storefront
/// label is an unusually strong nomination, not proof of identity.
pub(super) fn embedded_title(a: &str, b: &str) -> bool {
    let exact = |plain: &str, localized: &str| {
        if search_cards::japanese_or_chinese(plain) || !search_cards::japanese_or_chinese(localized)
        {
            return false;
        }
        let plain = search_cards::label(plain);
        let latin_part: String = localized
            .chars()
            .map(|ch| {
                if matches!(ch, '\u{3040}'..='\u{30ff}' | '\u{3400}'..='\u{9fff}') {
                    ' '
                } else {
                    ch
                }
            })
            .collect();
        let localized = search_cards::label(&latin_part);
        let plain_words: Vec<_> = plain.split_whitespace().collect();
        let mut translated_words: Vec<_> = localized.split_whitespace().collect();
        // A bilingual title can repeat its volume number immediately after
        // the translated prefix, e.g. 行于命途1 Experience the Paths Vol. 1.
        // Drop that leading duplicate only when the trailing volume agrees.
        if translated_words.len() > 3
            && translated_words[0].chars().all(|ch| ch.is_ascii_digit())
            && translated_words.last() == translated_words.first()
            && matches!(
                translated_words[translated_words.len() - 2],
                "vol" | "volume" | "part"
            )
        {
            translated_words.remove(0);
        }
        let contains = |short: &[&str], long: &[&str]| {
            let distinctive = short.iter().any(|word| {
                word.chars().count() >= 3
                    && !matches!(
                        *word,
                        "original"
                            | "game"
                            | "soundtrack"
                            | "album"
                            | "single"
                            | "track"
                            | "honkai"
                            | "star"
                            | "rail"
                            | "genshin"
                            | "impact"
                            | "the"
                            | "vol"
                    )
            });
            distinctive
                && (short.len() >= 2 || short.first().is_some_and(|word| word.len() >= 6))
                && long.windows(short.len()).any(|window| window == short)
        };
        contains(&plain_words, &translated_words) || contains(&translated_words, &plain_words)
    };
    exact(a, b) || exact(b, a)
}

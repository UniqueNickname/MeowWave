//! Query analysis for local catalog search. Search candidates are never
//! evidence that two recordings, artists or releases are the same entity.
use unicode_normalization::{char::is_combining_mark, UnicodeNormalization};

pub const REVISION: u16 = 1;
pub const MAX_INPUT: usize = 200;
const MAX_WORDS: usize = 24;
const MAX_VARIANTS: usize = 4;
const MAX_PROBES: usize = 12;
const MAX_FUZZY_CHARS: usize = 48;

// Positional mappings use ordinary keyboard rows, not letter lookalikes.
const EN: &str = "`qwertyuiop[]asdfghjkl;'zxcvbnm,.";
const RU: &str = "ёйцукенгшщзхъфывапролджэячсмитьбю";

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct QueryPlan {
    pub normalized: String,
    pub variants: Vec<String>,
    /// These are literal trigrams intended for a bounded index probe; they
    /// are never sent to a provider and never interpreted as user FTS syntax.
    pub probes: Vec<String>,
}

impl QueryPlan {
    pub fn new(query: &str) -> Option<Self> {
        if query.chars().any(char::is_control) || query.chars().count() > MAX_INPUT {
            return None;
        }
        let normalized = words(query);
        if normalized.is_empty() || normalized.split_whitespace().count() > MAX_WORDS {
            return None;
        }
        let mut variants = Vec::with_capacity(MAX_VARIANTS);
        let folded = fold_for_comparison(&normalized);
        let transliterated = transliterate(&folded);
        let mut insert = |variant: String| {
            if variants.len() < MAX_VARIANTS
                && variant != normalized
                && !variant.is_empty()
                && variant.chars().count() <= MAX_INPUT
                && !variants.contains(&variant)
            {
                variants.push(variant);
            }
        };
        // Layout happens before punctuation is split: [, ], ;, ', . and ,
        // are letters when typed while the English keyboard is active.
        if let Some(alternate) = keyboard(query) {
            insert(words(&alternate));
        }
        insert(folded);
        if let Some(romanized) = transliterated {
            insert(romanized);
        }
        let short = normalized.chars().filter(|ch| !ch.is_whitespace()).count() < 4;
        let probes = if short {
            Vec::new()
        } else {
            probes(&normalized)
        };
        Some(Self {
            normalized,
            variants,
            probes,
        })
    }
}

pub fn words(value: &str) -> String {
    let mut out = String::new();
    let mut space = false;
    for ch in value.nfkc().flat_map(char::to_lowercase) {
        if ch.is_alphanumeric() || (is_combining_mark(ch) && !space && !out.is_empty()) {
            if space {
                out.push(' ');
            }
            match ch {
                'ß' => out.push_str("ss"),
                'ς' => out.push('σ'),
                other => out.push(other),
            }
            space = false;
        } else {
            space = !out.is_empty();
        }
    }
    out
}

fn fold_for_comparison(value: &str) -> String {
    let mut latin = false;
    let decomposed: String = value
        .nfd()
        .filter(|ch| {
            if is_combining_mark(*ch) {
                return !latin;
            }
            latin = ch.is_ascii_alphabetic();
            true
        })
        .collect();
    decomposed.nfc().collect()
}

fn keyboard(value: &str) -> Option<String> {
    let (mut latin, mut cyrillic) = (0, 0);
    let value = value
        .nfkc()
        .flat_map(char::to_lowercase)
        .collect::<String>();
    for ch in value.chars() {
        if ch.is_ascii_alphabetic() {
            latin += 1;
        }
        if RU.contains(ch) {
            cyrillic += 1;
        } else if ch.is_alphabetic() && !ch.is_ascii_alphabetic() {
            return None;
        }
    }
    let (from, to) = match (latin, cyrillic) {
        (0, n) if n >= 3 => (RU, EN),
        (n, 0) if n >= 3 => (EN, RU),
        _ => return None, // do not rewrite intentionally mixed scripts
    };
    Some(
        value
            .chars()
            .map(|ch| {
                from.chars()
                    .position(|key| key == ch)
                    .and_then(|index| to.chars().nth(index))
                    .unwrap_or(ch)
            })
            .collect(),
    )
}

fn transliterate(value: &str) -> Option<String> {
    const ROMAN: [&str; 33] = [
        "a", "b", "v", "g", "d", "e", "yo", "zh", "z", "i", "y", "k", "l", "m", "n", "o", "p", "r",
        "s", "t", "u", "f", "kh", "ts", "ch", "sh", "shch", "", "y", "", "e", "yu", "ya",
    ];
    const CYRILLIC: &str = "абвгдеёжзийклмнопрстуфхцчшщъыьэюя";
    let mut seen = false;
    let mut out = String::new();
    for ch in value.chars() {
        if let Some(index) = CYRILLIC.chars().position(|letter| letter == ch) {
            seen = true;
            out.push_str(ROMAN[index]);
        } else {
            out.push(ch);
        }
    }
    seen.then_some(out)
}

fn probes(value: &str) -> Vec<String> {
    let mut terms = value
        .split_whitespace()
        .filter(|word| word.chars().count() >= 3)
        .take(6)
        .collect::<Vec<_>>();
    terms.sort_by_key(|word| std::cmp::Reverse(word.chars().count()));
    let mut probes = Vec::new();
    for token in terms {
        let chars: Vec<_> = token.chars().take(MAX_FUZZY_CHARS).collect();
        // Start, end and interior anchors survive omissions or substitutions
        // in different positions. Keep a fixed bound for busy prefixes.
        for i in [0, chars.len() - 3, (chars.len() - 3) / 2, 1, 2] {
            let Some(slice) = chars.get(i..i + 3) else {
                continue;
            };
            let probe = slice.iter().collect::<String>();
            if !probes.contains(&probe) {
                probes.push(probe);
            }
            if probes.len() == MAX_PROBES {
                return probes;
            }
        }
    }
    probes
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Match {
    Exact,
    Prefix,
    Normalized,
    Near(u8),
    NoMatch,
}

/// Rank one candidate's verified names, independently of its popularity.
pub fn match_quality(query: &str, candidate: &str) -> Match {
    let input = words(query);
    let name = words(candidate);
    if input.is_empty() || name.is_empty() {
        return Match::NoMatch;
    }
    if input == name {
        return Match::Exact;
    }
    if name.starts_with(&input) {
        return Match::Prefix;
    }
    let folded = fold_for_comparison(&input).replace(' ', "");
    let target = fold_for_comparison(&name).replace(' ', "");
    if folded == target {
        return Match::Normalized;
    }
    let a: Vec<_> = folded.chars().collect();
    let b: Vec<_> = target.chars().collect();
    let limit = match a.len() {
        4..=8 => 1,
        9..=MAX_FUZZY_CHARS => 2,
        _ => return Match::NoMatch,
    };
    if b.len() > MAX_FUZZY_CHARS || a.len().abs_diff(b.len()) > limit {
        return Match::NoMatch;
    }
    let d = distance(&a, &b);
    if d <= limit {
        Match::Near(d as u8)
    } else {
        Match::NoMatch
    }
}

fn distance(a: &[char], b: &[char]) -> usize {
    // Optimal string alignment: one adjacent transposition, insertion,
    // deletion or substitution costs one. Three bounded rows only.
    let mut before = vec![0; b.len() + 1];
    let mut previous: Vec<_> = (0..=b.len()).collect();
    let mut current = vec![0; b.len() + 1];
    for (i, left) in a.iter().enumerate() {
        current[0] = i + 1;
        for (j, right) in b.iter().enumerate() {
            current[j + 1] = (previous[j + 1] + 1)
                .min(current[j] + 1)
                .min(previous[j] + usize::from(left != right));
            if i > 0 && j > 0 && left == &b[j - 1] && &a[i - 1] == right {
                current[j + 1] = current[j + 1].min(before[j - 1] + 1);
            }
        }
        std::mem::swap(&mut before, &mut previous);
        std::mem::swap(&mut previous, &mut current);
    }
    previous[b.len()]
}

#[cfg(test)]
mod tests;

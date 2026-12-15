//! Unicode normalization, independent of recording identity.
use unicode_normalization::UnicodeNormalization;

pub(crate) fn normalize(value: &str, compact: bool) -> String {
    let mut result = String::new();
    let mut space = false;
    for ch in value.nfkc().flat_map(char::to_lowercase) {
        let ch = if ch == 'ё' { 'е' } else { ch };
        if compact && matches!(ch, '\'' | '’' | '.' | '/' | '\\') {
            continue;
        }
        if ch.is_alphanumeric() {
            if space && !result.is_empty() {
                result.push(' ');
            }
            result.push(ch);
            space = false;
        } else {
            space = true;
        }
    }
    result
}

pub(crate) fn equivalent(left: &str, right: &str) -> bool {
    [false, true].into_iter().any(|compact| {
        let left = normalize(left, compact);
        !left.is_empty() && left == normalize(right, compact)
    })
}


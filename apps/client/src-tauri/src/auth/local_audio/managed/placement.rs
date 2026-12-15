//! Normalize optional placement metadata before reporting a download.
pub(super) fn display_name(value: &str) -> Option<String> {
    let value = value.trim();
    (!value.is_empty() && !value.chars().any(char::is_control))
        .then(|| value.chars().take(300).collect())
}
